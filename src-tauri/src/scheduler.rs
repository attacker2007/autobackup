use crate::db::Database;
use crate::engine::rcd::RcloneDaemon;
use crate::engine::session::SessionManager;
use crate::models::{TaskProgress, TransferJob, TransferRun};
use crate::plugins::PluginHost;
use chrono::{DateTime, Local, Timelike, Utc};
use cron::Schedule;
use std::collections::HashMap;
use std::path::Path;
use std::str::FromStr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use tauri_plugin_notification::NotificationExt;
use tokio::sync::{Mutex, RwLock};
use uuid::Uuid;

struct ActiveRun {
    rcd_job_id: Option<u64>,
    run_id: String,
    started_at: Instant,
    peak_speed_bps: f64,
    temp_zip_path: Option<std::path::PathBuf>,
}

#[derive(Debug, Clone, Default)]
pub struct DevicePowerState {
    pub metered: bool,
    pub battery_pct: Option<u8>,
    pub charging: bool,
}

pub struct JobScheduler {
    db: Arc<Database>,
    daemon: Arc<RcloneDaemon>,
    sessions: Arc<SessionManager>,
    plugins: Arc<PluginHost>,
    active: Mutex<HashMap<String, ActiveRun>>,
    app_handle: RwLock<Option<AppHandle>>,
    power_state: RwLock<DevicePowerState>,
}

impl JobScheduler {
    pub fn new(
        db: Arc<Database>,
        daemon: Arc<RcloneDaemon>,
        sessions: Arc<SessionManager>,
        plugins: Arc<PluginHost>,
    ) -> Arc<Self> {
        Arc::new(Self {
            db,
            daemon,
            sessions,
            plugins,
            active: Mutex::new(HashMap::new()),
            app_handle: RwLock::new(None),
            power_state: RwLock::new(DevicePowerState::default()),
        })
    }

    pub async fn update_power_state(&self, state: DevicePowerState) {
        let mut guard = self.power_state.write().await;
        *guard = state;
    }

    pub async fn set_app_handle(&self, handle: AppHandle) {
        let mut guard = self.app_handle.write().await;
        *guard = Some(handle);
    }

    async fn emit_jobs_updated(&self) {
        if let Some(handle) = self.app_handle.read().await.as_ref() {
            let _ = handle.emit("jobs:updated", serde_json::json!({}));
        }
    }

    async fn emit_preflight(&self, payload: serde_json::Value) {
        if let Some(handle) = self.app_handle.read().await.as_ref() {
            let _ = handle.emit("job:preflight", payload);
        }
    }

    pub async fn emit_task_progress(&self, progress: TaskProgress) {
        if let Some(handle) = self.app_handle.read().await.as_ref() {
            let _ = handle.emit("task:progress", &progress);
        }
    }

    async fn send_os_notification(&self, title: &str, body: &str) {
        let enabled = self
            .db
            .get_settings()
            .map(|s| s.notifications_enabled)
            .unwrap_or(true);
        if !enabled {
            return;
        }
        if let Some(handle) = self.app_handle.read().await.as_ref() {
            let _ = handle.notification().builder().title(title).body(body).show();
        }
    }

    pub async fn active_job_ids(&self) -> Vec<String> {
        let map = self.active.lock().await;
        map.keys().cloned().collect()
    }

    pub async fn is_running(&self, job_id: &str) -> bool {
        let map = self.active.lock().await;
        map.contains_key(job_id)
    }

    /// Ensures every enabled scheduled job has a valid future `next_run_at`
    /// and disabled/manual jobs have `next_run_at = None`.
    pub async fn reconcile_schedules(&self) {
        let jobs = match self.db.list_jobs() {
            Ok(j) => j,
            Err(_) => return,
        };
        for job in jobs {
            if !job.enabled || job.schedule_cron.trim().is_empty() {
                if job.next_run_at.is_some() {
                    let _ = self.db.set_job_next_run(&job.id, None);
                }
                continue;
            }
            let needs_recompute = match &job.next_run_at {
                None => true,
                Some(ts) => DateTime::parse_from_rfc3339(ts).is_err(),
            };
            if needs_recompute {
                if let Some(next) = compute_next_run(&job.schedule_cron) {
                    let _ = self.db.set_job_next_run(&job.id, Some(&next));
                }
            }
        }
    }

    /// Triggers a job immediately (manual or scheduled) and monitors it asynchronously.
    pub async fn trigger_job(self: &Arc<Self>, job: TransferJob) -> Result<String, String> {
        self.trigger_job_attempt(job, 0).await
    }

    fn trigger_job_attempt<'a>(
        self: &'a Arc<Self>,
        job: TransferJob,
        attempt: u32,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<String, String>> + Send + 'a>> {
        Box::pin(async move {
        {
            let map = self.active.lock().await;
            if map.contains_key(&job.id) {
                return Err("Job is already running".into());
            }
            let settings = self.db.get_settings().unwrap_or_default();
            if map.len() >= settings.max_concurrent_jobs as usize {
                return Err(format!(
                    "Max concurrent jobs ({}) reached",
                    settings.max_concurrent_jobs
                ));
            }
        }

        let now_str = Utc::now().to_rfc3339();
        let next_run = if job.enabled {
            compute_next_run(&job.schedule_cron)
        } else {
            None
        };

        // Pre-flight redundancy check: verify local source exists before spawning rclone
        let is_local_src =
            job.source_remote.trim().is_empty() || job.source_remote.eq_ignore_ascii_case("local");
        let norm_src = if is_local_src {
            crate::engine::rcd::normalize_local_path(&job.source_path)
        } else {
            job.source_path.clone()
        };

        if is_local_src && !Path::new(&norm_src).exists() {
            let err = format!("Source path does not exist: {}", job.source_path);
            self.record_preflight_failure(&job, &now_str, next_run.as_deref(), "failed", &err)
                .await;
            return Err(err);
        }

        // Register run as actively running IMMEDIATELY so UI shows "Currently running"
        // throughout zipping, pre-flight scanning, storage verification, and transfer!
        let run_id = Uuid::new_v4().to_string();
        let run = TransferRun {
            id: run_id.clone(),
            job_id: job.id.clone(),
            job_name: job.name.clone(),
            mode: job.mode.as_str().to_string(),
            source_label: job.source_fs(),
            dest_label: job.dest_fs(),
            status: "running".into(),
            bytes_transferred: 0,
            files_transferred: 0,
            avg_speed_bps: 0.0,
            peak_speed_bps: 0.0,
            duration_ms: 0,
            error_message: None,
            started_at: now_str.clone(),
            finished_at: None,
        };
        let _ = self.db.insert_run(&run);
        let _ = self.db.record_job_outcome(
            &job.id,
            "running",
            Some(&now_str),
            next_run.as_deref(),
            None,
            false,
            false,
        );

        {
            let mut map = self.active.lock().await;
            map.insert(
                job.id.clone(),
                ActiveRun {
                    rcd_job_id: None,
                    run_id: run_id.clone(),
                    started_at: Instant::now(),
                    peak_speed_bps: 0.0,
                    temp_zip_path: None,
                },
            );
        }

        self.emit_jobs_updated().await;

        let scheduler = Arc::clone(self);
        let run_id_ret = run_id.clone();
        tokio::spawn(async move {
            scheduler
                .execute_job_pipeline(job, run_id, norm_src, is_local_src, next_run, attempt)
                .await;
        });

        Ok(run_id_ret)
        })
    }

    async fn execute_job_pipeline(
        self: Arc<Self>,
        job: TransferJob,
        run_id: String,
        norm_src: String,
        is_local_src: bool,
        next_run: Option<String>,
        attempt: u32,
    ) {
        let task_id = format!("job-{}", job.id);

        // On retry attempts, proactively refresh remote OAuth sessions before starting
        if attempt > 0 {
            self.emit_task_progress(TaskProgress {
                task_id: task_id.clone(),
                job_id: Some(job.id.clone()),
                title: format!("Refreshing sessions: {}", job.name),
                detail: "Refreshing cloud OAuth tokens before retry...".into(),
                percent: None,
                active: true,
            })
            .await;
            if !is_local_src {
                let _ = self.sessions.check_remote(&job.source_remote).await;
            }
            if !job.dest_remote.trim().is_empty() && !job.dest_remote.eq_ignore_ascii_case("local")
            {
                let _ = self.sessions.check_remote(&job.dest_remote).await;
            }
        }

        // Read active plugin settings that influence transfer, scanning, and compression behavior
        let use_smart_filters = self.plugins.is_enabled("smart-filters").await;
        let filter_preset = if use_smart_filters {
            self.plugins
                .get_setting("smart-optimizer", "filter_preset")
                .await
                .unwrap_or_else(|| "dev_full".into())
        } else {
            "off".into()
        };

        let use_bw_scheduler = self.plugins.is_enabled("bandwidth-scheduler").await;
        let daytime_cap = if use_bw_scheduler {
            self.plugins
                .get_setting("smart-optimizer", "daytime_bw_cap")
                .await
                .unwrap_or_else(|| "10M".into())
        } else {
            "off".into()
        };
        let override_bw = if use_bw_scheduler
            && daytime_cap != "off"
            && job.bw_limit.trim().is_empty()
            && (9..18).contains(&Local::now().hour())
        {
            Some(daytime_cap.as_str())
        } else {
            None
        };

        let storage_saver_on = self.plugins.is_enabled("storage-saver").await;
        let comp_setting = if storage_saver_on {
            self.plugins
                .get_setting("storage-saver", "compression_level")
                .await
                .unwrap_or_else(|| "balanced".into())
        } else {
            "fast".into()
        };
        let compression_level: u32 = match comp_setting.as_str() {
            "maximum" => 9,
            "balanced" => 6,
            _ => 1,
        };
        let skip_incompressible = self
            .plugins
            .get_setting("storage-saver", "skip_incompressible")
            .await
            .map(|v| v != "false")
            .unwrap_or(true);
        let cpu_profile = self
            .plugins
            .get_setting("storage-saver", "cpu_profile")
            .await
            .unwrap_or_else(|| "gentle".into());
        let max_workers: usize = match cpu_profile.as_str() {
            "eco" => 1,
            "turbo" => std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(4)
                .clamp(2, 6),
            _ => crate::engine::rcd::default_gentle_workers(),
        };

        let mut transfer_job = job.clone();
        let mut override_dst_filename: Option<String> = None;

        if job.zip_before_upload && is_local_src && Path::new(&norm_src).is_dir() {
            let safe_name: String = job
                .name
                .trim()
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                        c
                    } else {
                        '_'
                    }
                })
                .collect();
            let zip_name = if safe_name.is_empty() {
                format!("backup_{}.zip", &job.id[..8.min(job.id.len())])
            } else {
                format!("{safe_name}.zip")
            };
            // Use a unique per-run local filename so retries never collide with an in-flight upload
            let local_zip_name = format!(
                "{}_{}.zip",
                zip_name.trim_end_matches(".zip"),
                &run_id[..8.min(run_id.len())]
            );

            // Pick the local temp directory with the most free space (avoids C: drive os error 112
            // when backing up large folders from D:/F: drives)
            let src_dir = std::path::PathBuf::from(&norm_src);
            let mut candidates: Vec<std::path::PathBuf> = vec![self
                .daemon
                .config_path()
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join("tmp")];
            if let Some(src_parent) = src_dir.parent() {
                candidates.push(src_parent.join(".autobackup_tmp"));
            }
            candidates.push(std::env::temp_dir().join("autobackup_tmp"));

            let mut best_dir = candidates[0].clone();
            let mut best_free: u64 = 0;
            for cand in &candidates {
                let probe_path = cand.to_string_lossy().to_string();
                if let Some(free) = self.daemon.about_dest_free("local", &probe_path).await {
                    if free > best_free {
                        best_free = free;
                        best_dir = cand.clone();
                    }
                }
            }

            // Single-pass fast directory scan (used for both local space check AND zipping — no duplicate walk)
            let scan_dir = src_dir.clone();
            let scan_preset = filter_preset.clone();
            let scan_res = tokio::task::spawn_blocking(move || {
                crate::engine::rcd::scan_local_dir(&scan_dir, &scan_preset)
            })
            .await
            .map_err(|e| format!("Scan task failed: {e}"))
            .and_then(|r| r);

            let (scanned_files, est_src_bytes) = match scan_res {
                Ok(v) => v,
                Err(err) => {
                    self.abort_active_run(&job, &run_id, next_run.as_deref(), "failed", &err)
                        .await;
                    return;
                }
            };

            if scanned_files.is_empty() {
                self.finish_active_as_up_to_date(&job, &run_id, next_run.as_deref())
                    .await;
                return;
            }

            if best_free > 0 && est_src_bytes > 0 && best_free < (est_src_bytes / 4).max(16 * 1024 * 1024) {
                let err = format!(
                    "Not enough local disk space at '{}' to create temporary ZIP archive: source is {}, only {} free locally. Free local space or disable 'Zip folder before uploading'.",
                    best_dir.display(),
                    format_human_bytes(est_src_bytes),
                    format_human_bytes(best_free)
                );
                self.abort_active_run(&job, &run_id, next_run.as_deref(), "insufficient_space", &err)
                    .await;
                return;
            }

            let zip_dest = best_dir.join(&local_zip_name);
            override_dst_filename = Some(zip_name.clone());

            {
                let mut map = self.active.lock().await;
                if let Some(a) = map.get_mut(&job.id) {
                    a.temp_zip_path = Some(zip_dest.clone());
                } else {
                    return; // Stopped by user
                }
            }

            let level_label = match compression_level {
                9 => "Max Level 9",
                6 => "Balanced Level 6",
                _ => "Fast Level 1",
            };
            self.emit_task_progress(TaskProgress {
                task_id: task_id.clone(),
                job_id: Some(job.id.clone()),
                title: format!("Zipping: {} ({level_label})", job.name),
                detail: format!(
                    "Found {} files ({}) — compressing...",
                    scanned_files.len(),
                    format_human_bytes(est_src_bytes)
                ),
                percent: Some(0.0),
                active: true,
            })
            .await;

            let zip_dest_clone = zip_dest.clone();
            let handle_opt = self.app_handle.read().await.clone();
            let prog_task_id = task_id.clone();
            let prog_job_id = job.id.clone();
            let prog_title = format!("Zipping: {} ({level_label})", job.name);
            let zip_opts = crate::engine::rcd::ZipOptions {
                filter_preset: filter_preset.clone(),
                compression_level,
                skip_incompressible,
                max_workers,
            };

            let zip_res = tokio::task::spawn_blocking(move || {
                crate::engine::rcd::zip_files_with_progress(
                    scanned_files,
                    &zip_dest_clone,
                    &zip_opts,
                    |done, total, rel| {
                        if let Some(ref h) = handle_opt {
                            let pct = if total > 0 {
                                (done as f64 / total as f64) * 100.0
                            } else {
                                100.0
                            };
                            let _ = h.emit(
                                "task:progress",
                                &TaskProgress {
                                    task_id: prog_task_id.clone(),
                                    job_id: Some(prog_job_id.clone()),
                                    title: prog_title.clone(),
                                    detail: format!("{done} / {total} files — {rel}"),
                                    percent: Some(pct),
                                    active: true,
                                },
                            );
                        }
                    },
                )
            })
            .await
            .map_err(|e| format!("Zip task failed: {e}"))
            .and_then(|r| r);

            let (archived_files, zip_bytes) = match zip_res {
                Ok(v) => v,
                Err(err) => {
                    self.clear_task_progress(&task_id).await;
                    let enriched = if err.to_lowercase().contains("os error 112")
                        || err.to_lowercase().contains("not enough space")
                    {
                        format!(
                            "Not enough local disk space at '{}' while creating temporary ZIP archive (source size {}, {} free locally): {err}",
                            best_dir.display(),
                            format_human_bytes(est_src_bytes),
                            format_human_bytes(best_free)
                        )
                    } else {
                        err
                    };
                    self.abort_active_run(&job, &run_id, next_run.as_deref(), "failed", &enriched)
                        .await;
                    return;
                }
            };

            // Check if stopped while zipping
            if !self.is_running(&job.id).await {
                let _ = std::fs::remove_file(&zip_dest);
                self.clear_task_progress(&task_id).await;
                return;
            }

            if archived_files == 0 {
                self.clear_task_progress(&task_id).await;
                self.finish_active_as_up_to_date(&job, &run_id, next_run.as_deref())
                    .await;
                return;
            }

            self.emit_task_progress(TaskProgress {
                task_id: task_id.clone(),
                job_id: Some(job.id.clone()),
                title: format!("Checking storage: {}", job.name),
                detail: format!(
                    "Archive ready ({}, {archived_files} files) — checking free space...",
                    format_human_bytes(zip_bytes)
                ),
                percent: None,
                active: true,
            })
            .await;

            let free_bytes = self
                .daemon
                .about_dest_free(&job.dest_remote, &job.dest_path)
                .await;
            if let Some(free) = free_bytes {
                // If overwriting an existing archive (and no backup_dir), include its size in effective free space
                let replaceable = if job.backup_dir.trim().is_empty() {
                    self.daemon
                        .dest_file_size(&job.dest_remote, &job.dest_path, &zip_name)
                        .await
                        .unwrap_or(0)
                } else {
                    0
                };
                let effective_free = free.saturating_add(replaceable);
                if zip_bytes > effective_free {
                    let err = format!(
                        "Not enough storage on {}: need {} for zip archive, only {} available",
                        job.dest_fs(),
                        format_human_bytes(zip_bytes),
                        format_human_bytes(effective_free)
                    );
                    self.clear_task_progress(&task_id).await;
                    self.abort_active_run(
                        &job,
                        &run_id,
                        next_run.as_deref(),
                        "insufficient_space",
                        &err,
                    )
                    .await;
                    self.emit_preflight(serde_json::json!({
                        "jobId": job.id,
                        "jobName": job.name,
                        "status": "insufficient_space",
                        "filesToTransfer": 1,
                        "bytesToTransfer": zip_bytes,
                        "deletes": 0,
                        "freeBytes": effective_free
                    }))
                    .await;
                    return;
                }
            }

            self.clear_task_progress(&task_id).await;
            self.emit_preflight(serde_json::json!({
                "jobId": job.id,
                "jobName": job.name,
                "status": "starting",
                "filesToTransfer": 1,
                "bytesToTransfer": zip_bytes,
                "deletes": 0,
                "freeBytes": free_bytes
            }))
            .await;

            transfer_job.source_path = zip_dest.to_string_lossy().to_string();
            if transfer_job.mode == crate::models::TransferMode::Move {
                transfer_job.mode = crate::models::TransferMode::Copy;
            }
        } else {
            self.emit_task_progress(TaskProgress {
                task_id: task_id.clone(),
                job_id: Some(job.id.clone()),
                title: format!("Scanning: {}", job.name),
                detail: "Checking changed files & destination storage...".into(),
                percent: None,
                active: true,
            })
            .await;

            // Verify local source folder is actually readable before dry-run (catches Android missing All Files Access)
            if is_local_src && Path::new(&norm_src).is_dir() {
                if let Err(e) = std::fs::read_dir(&norm_src) {
                    let err = format!(
                        "Cannot read local folder '{}': {e}. On Android, grant 'All Files Access' in Android Settings → Apps → AutoBackup → Permissions.",
                        norm_src
                    );
                    self.clear_task_progress(&task_id).await;
                    self.abort_active_run(&job, &run_id, next_run.as_deref(), "failed", &err)
                        .await;
                    return;
                }
            }

            match self.daemon.estimate_transfer(&job, &filter_preset).await {
                Ok(est) => {
                    if !self.is_running(&job.id).await {
                        self.clear_task_progress(&task_id).await;
                        return;
                    }
                    if est.files_to_transfer == 0 && est.bytes_to_transfer == 0 && est.deletes == 0 {
                        // Guard against false "Already Synced" on Android Scoped Storage when rclone sees 0 files
                        if is_local_src && est.listed == 0 && est.checks == 0 && Path::new(&norm_src).is_dir() {
                            let (local_files, _) = crate::engine::rcd::estimate_local_dir_bytes(
                                Path::new(&norm_src),
                                &filter_preset,
                            );
                            if local_files == 0 && cfg!(target_os = "android") {
                                let err = format!(
                                    "No readable files found in '{}' (Android storage permission may be missing). Grant 'All Files Access' in Android Settings → Apps → AutoBackup → Permissions and try again.",
                                    norm_src
                                );
                                self.clear_task_progress(&task_id).await;
                                self.abort_active_run(
                                    &job,
                                    &run_id,
                                    next_run.as_deref(),
                                    "failed",
                                    &err,
                                )
                                .await;
                                return;
                            }
                        }
                        self.clear_task_progress(&task_id).await;
                        self.finish_active_as_up_to_date(&job, &run_id, next_run.as_deref())
                            .await;
                        return;
                    }

                    let free_bytes = self
                        .daemon
                        .about_dest_free(&job.dest_remote, &job.dest_path)
                        .await;
                    if let Some(free) = free_bytes {
                        if est.bytes_to_transfer > free {
                            let err = format!(
                                "Not enough cloud storage on {}: need {} ({} file(s)), only {} available",
                                job.dest_fs(),
                                format_human_bytes(est.bytes_to_transfer),
                                est.files_to_transfer,
                                format_human_bytes(free)
                            );
                            self.clear_task_progress(&task_id).await;
                            self.abort_active_run(
                                &job,
                                &run_id,
                                next_run.as_deref(),
                                "insufficient_space",
                                &err,
                            )
                            .await;
                            self.emit_preflight(serde_json::json!({
                                "jobId": job.id,
                                "jobName": job.name,
                                "status": "insufficient_space",
                                "filesToTransfer": est.files_to_transfer,
                                "bytesToTransfer": est.bytes_to_transfer,
                                "deletes": est.deletes,
                                "freeBytes": free
                            }))
                            .await;
                            return;
                        }
                    }

                    self.emit_preflight(serde_json::json!({
                        "jobId": job.id,
                        "jobName": job.name,
                        "status": "starting",
                        "filesToTransfer": est.files_to_transfer,
                        "bytesToTransfer": est.bytes_to_transfer,
                        "deletes": est.deletes,
                        "freeBytes": free_bytes
                    }))
                    .await;
                }
                Err(est_err) => {
                    let lower = est_err.to_lowercase();
                    if lower.contains("permission denied") || lower.contains("access is denied") {
                        self.clear_task_progress(&task_id).await;
                        self.abort_active_run(
                            &job,
                            &run_id,
                            next_run.as_deref(),
                            "failed",
                            &est_err,
                        )
                        .await;
                        return;
                    }
                }
            }
            self.clear_task_progress(&task_id).await;
        }

        if !self.is_running(&job.id).await {
            return;
        }

        let rcd_job_id = match self
            .daemon
            .start_job(
                &transfer_job,
                &run_id,
                &filter_preset,
                override_bw,
                override_dst_filename.as_deref(),
            )
            .await
        {
            Ok(id) => id,
            Err(err) => {
                self.abort_active_run(&job, &run_id, next_run.as_deref(), "failed", &err)
                    .await;
                return;
            }
        };

        {
            let mut map = self.active.lock().await;
            if let Some(a) = map.get_mut(&job.id) {
                a.rcd_job_id = Some(rcd_job_id);
            } else {
                let _ = self.daemon.stop_job(rcd_job_id).await;
                return;
            }
        }

        self.plugins
            .dispatch_hook(
                "on_job_start",
                serde_json::json!({
                    "jobId": job.id,
                    "jobName": job.name,
                    "runId": run_id,
                    "mode": job.mode.as_str(),
                    "attempt": attempt + 1
                }),
            )
            .await;

        self.watch_job_completion(job, run_id, rcd_job_id, attempt, filter_preset)
            .await;
    }

    async fn clear_task_progress(&self, task_id: &str) {
        self.emit_task_progress(TaskProgress {
            task_id: task_id.to_string(),
            job_id: None,
            title: String::new(),
            detail: String::new(),
            percent: None,
            active: false,
        })
        .await;
    }

    async fn abort_active_run(
        &self,
        job: &TransferJob,
        run_id: &str,
        next_run: Option<&str>,
        status: &str,
        err: &str,
    ) {
        let removed = {
            let mut map = self.active.lock().await;
            map.remove(&job.id)
        };
        if let Some(zp) = removed.as_ref().and_then(|a| a.temp_zip_path.as_ref()) {
            let _ = std::fs::remove_file(zp);
        }
        let duration_ms = removed
            .map(|a| a.started_at.elapsed().as_millis() as u64)
            .unwrap_or(0);
        let _ = self.db.finish_run(run_id, status, 0, 0, 0.0, 0.0, duration_ms, Some(err));
        let _ = self.db.record_job_outcome(
            &job.id,
            status,
            None,
            next_run,
            Some(err),
            false,
            true,
        );
        self.emit_jobs_updated().await;
        self.plugins
            .dispatch_hook(
                "on_job_error",
                serde_json::json!({
                    "jobId": job.id,
                    "jobName": job.name,
                    "runId": run_id,
                    "status": status,
                    "mode": job.mode.as_str(),
                    "destLabel": job.dest_fs(),
                    "bwLimit": job.bw_limit,
                    "bytesTransferred": 0,
                    "filesTransferred": 0,
                    "avgSpeedBps": 0.0,
                    "error": err
                }),
            )
            .await;
        self.send_os_notification(&format!("Backup failed: {}", job.name), err)
            .await;
    }

    async fn finish_active_as_up_to_date(
        &self,
        job: &TransferJob,
        run_id: &str,
        next_run: Option<&str>,
    ) {
        let removed = {
            let mut map = self.active.lock().await;
            map.remove(&job.id)
        };
        if let Some(zp) = removed.as_ref().and_then(|a| a.temp_zip_path.as_ref()) {
            let _ = std::fs::remove_file(zp);
        }
        let duration_ms = removed
            .map(|a| a.started_at.elapsed().as_millis() as u64)
            .unwrap_or(0);
        let _ = self
            .db
            .finish_run(run_id, "up_to_date", 0, 0, 0.0, 0.0, duration_ms, None);
        let _ = self.db.record_job_outcome(
            &job.id,
            "up_to_date",
            None,
            next_run,
            None,
            true,
            false,
        );
        self.emit_jobs_updated().await;
        self.emit_preflight(serde_json::json!({
            "jobId": job.id,
            "jobName": job.name,
            "status": "up_to_date",
            "filesToTransfer": 0,
            "bytesToTransfer": 0,
            "deletes": 0,
            "freeBytes": serde_json::Value::Null
        }))
        .await;
        self.plugins
            .dispatch_hook(
                "on_job_complete",
                serde_json::json!({
                    "jobId": job.id,
                    "jobName": job.name,
                    "runId": run_id,
                    "status": "up_to_date",
                    "mode": job.mode.as_str(),
                    "destLabel": job.dest_fs(),
                    "bwLimit": job.bw_limit,
                    "bytesTransferred": 0,
                    "filesTransferred": 0,
                    "avgSpeedBps": 0.0,
                    "error": serde_json::Value::Null
                }),
            )
            .await;
        self.send_os_notification(
            &format!("Already synced: {}", job.name),
            "Everything is already up to date — nothing to transfer.",
        )
        .await;
    }

    async fn record_preflight_failure(
        &self,
        job: &TransferJob,
        now_str: &str,
        next_run: Option<&str>,
        status: &str,
        err: &str,
    ) {
        let run = TransferRun {
            id: Uuid::new_v4().to_string(),
            job_id: job.id.clone(),
            job_name: job.name.clone(),
            mode: job.mode.as_str().to_string(),
            source_label: job.source_fs(),
            dest_label: job.dest_fs(),
            status: status.into(),
            bytes_transferred: 0,
            files_transferred: 0,
            avg_speed_bps: 0.0,
            peak_speed_bps: 0.0,
            duration_ms: 0,
            error_message: Some(err.to_string()),
            started_at: now_str.to_string(),
            finished_at: Some(now_str.to_string()),
        };
        let _ = self.db.insert_run(&run);
        let _ = self.db.record_job_outcome(
            &job.id,
            status,
            Some(now_str),
            next_run,
            Some(err),
            false,
            true,
        );
        self.emit_jobs_updated().await;
        self.send_os_notification(
            &format!("Backup failed: {}", job.name),
            err,
        )
        .await;
    }

    pub async fn stop_job(&self, job_id: &str) -> Result<(), String> {
        let removed = {
            let mut map = self.active.lock().await;
            map.remove(job_id)
        };
        if let Some(active) = removed {
            if let Some(rcd_id) = active.rcd_job_id {
                let _ = self.daemon.stop_job(rcd_id).await;
            }
            if let Some(zp) = active.temp_zip_path {
                let _ = std::fs::remove_file(zp);
            }
            self.clear_task_progress(&format!("job-{job_id}")).await;
            let duration_ms = active.started_at.elapsed().as_millis() as u64;
            let _ = self.db.finish_run(
                &active.run_id,
                "cancelled",
                0,
                0,
                0.0,
                active.peak_speed_bps,
                duration_ms,
                Some("Stopped by user"),
            );
            let next_run = self
                .db
                .get_job(job_id)
                .ok()
                .flatten()
                .filter(|j| j.enabled)
                .and_then(|j| compute_next_run(&j.schedule_cron));
            let _ = self.db.record_job_outcome(
                job_id,
                "cancelled",
                None,
                next_run.as_deref(),
                Some("Stopped by user"),
                false,
                false,
            );
            self.emit_jobs_updated().await;
            Ok(())
        } else {
            Err("Job is not currently running".into())
        }
    }

    async fn watch_job_completion(
        self: Arc<Self>,
        job: TransferJob,
        run_id: String,
        rcd_job_id: u64,
        attempt: u32,
        filter_preset: String,
    ) {
        let job_id = job.id.clone();
        let job_name = job.name.clone();
        let schedule_cron = job.schedule_cron.clone();

        let mut last_bytes = 0u64;
        let mut last_files = 0u64;
        let mut peak_speed = 0.0f64;
        let mut group_errors = 0u64;
        let mut group_last_error: Option<String> = None;
        let mut group_fatal_error = false;
        let mut rpc_failures = 0u32;
        let mut idle_at_100_ticks = 0u32;

        loop {
            tokio::time::sleep(Duration::from_millis(1200)).await;

            // Check if cancelled externally
            {
                let map = self.active.lock().await;
                if !map.contains_key(&job_id) {
                    return;
                }
            }

            if let Some(gs) = self.daemon.group_stats(&run_id).await {
                let progressed = gs.bytes > last_bytes || gs.transfers > last_files;
                last_bytes = gs.bytes;
                last_files = gs.transfers;
                if gs.speed > peak_speed {
                    peak_speed = gs.speed;
                }
                if gs.errors > group_errors {
                    group_errors = gs.errors;
                }
                if gs.last_error.is_some() {
                    group_last_error = gs.last_error;
                }
                if gs.fatal_error {
                    group_fatal_error = true;
                }
                // Treat decaying sub-10 B/s speed with zero byte/file progress as stalled/idle
                if progressed || gs.speed >= 10.0 {
                    idle_at_100_ticks = 0;
                } else if last_bytes > 0 {
                    idle_at_100_ticks += 1;
                }
                let mut map = self.active.lock().await;
                if let Some(a) = map.get_mut(&job_id) {
                    a.peak_speed_bps = peak_speed;
                }
            }

            match self.daemon.job_status(rcd_job_id).await {
                Ok(status) => {
                    rpc_failures = 0;
                    let mut finished = status
                        .get("finished")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    // Guard against Android/mobile 100% stall where rclone already finished the job
                    // or hung on a dead socket at 100%
                    if !finished && idle_at_100_ticks >= 10 {
                        if self.daemon.is_rcd_job_still_running(rcd_job_id).await == Some(false) {
                            finished = true;
                        } else if idle_at_100_ticks >= 75 {
                            // Hard 90s stall guard: stop hung rcd job cleanly so retry can finish remaining files
                            let _ = self.daemon.stop_job(rcd_job_id).await;
                            finished = true;
                        }
                    }
                    if finished {
                        // Do one final group_stats check to catch any last-second file errors
                        if let Some(gs) = self.daemon.group_stats(&run_id).await {
                            last_bytes = last_bytes.max(gs.bytes);
                            last_files = last_files.max(gs.transfers);
                            group_errors = group_errors.max(gs.errors);
                            if gs.last_error.is_some() {
                                group_last_error = gs.last_error;
                            }
                            if gs.fatal_error {
                                group_fatal_error = true;
                            }
                        }

                        let rpc_success = status
                            .get("success")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                        let rpc_err_msg = status
                            .get("error")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.trim().is_empty())
                            .map(|s| s.to_string());

                        // Strict error detection: treat partial/file-level rclone errors as failures
                        let success = rpc_success && group_errors == 0 && !group_fatal_error;
                        let err_msg = if success {
                            None
                        } else {
                            rpc_err_msg.or(group_last_error).or_else(|| {
                                if group_errors > 0 {
                                    Some(format!(
                                        "Transfer finished with {group_errors} file error(s)"
                                    ))
                                } else {
                                    Some("Transfer failed without a detailed error message".into())
                                }
                            })
                        };

                        let removed = {
                            let mut map = self.active.lock().await;
                            map.remove(&job_id)
                        };
                        if let Some(zp) = removed.as_ref().and_then(|a| a.temp_zip_path.as_ref()) {
                            let _ = std::fs::remove_file(zp);
                        }
                        let duration_ms = removed
                            .map(|a| a.started_at.elapsed().as_millis() as u64)
                            .unwrap_or(0);
                        let avg_speed = if duration_ms > 0 {
                            (last_bytes as f64) / (duration_ms as f64 / 1000.0)
                        } else {
                            0.0
                        };

                        let final_status = if !success {
                            "failed"
                        } else if last_files == 0 && last_bytes == 0 {
                            "up_to_date"
                        } else {
                            "success"
                        };
                        let _ = self.db.finish_run(
                            &run_id,
                            final_status,
                            last_bytes,
                            last_files,
                            avg_speed,
                            peak_speed,
                            duration_ms,
                            err_msg.as_deref(),
                        );

                        let is_enabled = self
                            .db
                            .get_job(&job_id)
                            .ok()
                            .flatten()
                            .map(|j| j.enabled)
                            .unwrap_or(job.enabled);
                        let next_run = if is_enabled {
                            compute_next_run(&schedule_cron)
                        } else {
                            None
                        };

                        let consecutive_failures = self
                            .db
                            .record_job_outcome(
                                &job_id,
                                final_status,
                                None,
                                next_run.as_deref(),
                                err_msg.as_deref(),
                                success,
                                !success,
                            )
                            .unwrap_or(0);

                        self.emit_jobs_updated().await;

                        let hook_name = if success {
                            "on_job_complete"
                        } else {
                            "on_job_error"
                        };
                        self.plugins
                            .dispatch_hook(
                                hook_name,
                                serde_json::json!({
                                    "jobId": job_id,
                                    "jobName": job_name,
                                    "runId": run_id,
                                    "status": final_status,
                                    "mode": job.mode.as_str(),
                                    "destLabel": job.dest_fs(),
                                    "bwLimit": job.bw_limit,
                                    "bytesTransferred": last_bytes,
                                    "filesTransferred": last_files,
                                    "avgSpeedBps": avg_speed,
                                    "consecutiveFailures": consecutive_failures,
                                    "error": err_msg
                                }),
                            )
                            .await;

                        if success {
                            if final_status == "up_to_date" {
                                self.send_os_notification(
                                    &format!("Already synced: {job_name}"),
                                    "Everything is already up to date — nothing to transfer.",
                                )
                                .await;
                            } else {
                                self.send_os_notification(
                                    &format!("Backup passed: {job_name}"),
                                    &format!(
                                        "Transferred {last_files} file(s) ({}).",
                                        format_human_bytes(last_bytes)
                                    ),
                                )
                                .await;
                            }

                            // Optional Plugin: Auto Post-Sync Checksum Audit (skip for zip_before_upload since
                            // destination holds a single .zip archive rather than raw unpacked files)
                            let auto_verify = self
                                .plugins
                                .get_setting("transfer-safety-suite", "auto_post_verify")
                                .await
                                .map(|v| v != "false")
                                .unwrap_or(true);
                            if !job.zip_before_upload
                                && auto_verify
                                && self.plugins.is_enabled("post-sync-verify").await
                            {
                                let sched = Arc::clone(&self);
                                let verify_job = job.clone();
                                let verify_preset = filter_preset.clone();
                                tokio::spawn(async move {
                                    if let Ok(res) = sched
                                        .daemon
                                        .verify_job_integrity(&verify_job, &verify_preset)
                                        .await
                                    {
                                        if !res.ok {
                                            let msg = format!(
                                                "Post-sync checksum audit found {} difference(s): {}",
                                                res.differences, res.summary
                                            );
                                            sched
                                                .send_os_notification(
                                                    &format!("Integrity warning: {}", verify_job.name),
                                                    &msg,
                                                )
                                                .await;
                                            sched
                                                .plugins
                                                .dispatch_hook(
                                                    "on_job_error",
                                                    serde_json::json!({
                                                        "jobId": verify_job.id,
                                                        "jobName": verify_job.name,
                                                        "status": "integrity_mismatch",
                                                        "error": msg
                                                    }),
                                                )
                                                .await;
                                        }
                                    }
                                });
                            }
                        } else {
                            let err_text = err_msg
                                .clone()
                                .unwrap_or_else(|| "Unknown transfer error".into());
                            self.handle_failure_redundancy(
                                &job,
                                attempt,
                                consecutive_failures,
                                &err_text,
                                next_run.as_deref(),
                            )
                            .await;
                        }
                        return;
                    }
                }
                Err(rpc_err) => {
                    // If rclone already expired the finished job ID after bytes transferred, treat as completed
                    if rpc_err.to_lowercase().contains("job not found") && last_bytes > 0 && group_errors == 0 && !group_fatal_error {
                        let removed = {
                            let mut map = self.active.lock().await;
                            map.remove(&job_id)
                        };
                        if let Some(zp) = removed.as_ref().and_then(|a| a.temp_zip_path.as_ref()) {
                            let _ = std::fs::remove_file(zp);
                        }
                        let duration_ms = removed
                            .map(|a| a.started_at.elapsed().as_millis() as u64)
                            .unwrap_or(0);
                        let avg_speed = if duration_ms > 0 {
                            (last_bytes as f64) / (duration_ms as f64 / 1000.0)
                        } else {
                            0.0
                        };
                        let _ = self.db.finish_run(
                            &run_id,
                            "success",
                            last_bytes,
                            last_files.max(1),
                            avg_speed,
                            peak_speed,
                            duration_ms,
                            None,
                        );
                        let next_run = if job.enabled {
                            compute_next_run(&schedule_cron)
                        } else {
                            None
                        };
                        let _ = self.db.record_job_outcome(
                            &job_id,
                            "success",
                            None,
                            next_run.as_deref(),
                            None,
                            true,
                            false,
                        );
                        self.emit_jobs_updated().await;
                        return;
                    }

                    rpc_failures += 1;
                    // Tolerate transient daemon/RPC hiccups before declaring failure
                    if rpc_failures == 2 {
                        let _ = self.daemon.ensure_running().await;
                    }
                    if rpc_failures < 3 {
                        continue;
                    }

                    let removed = {
                        let mut map = self.active.lock().await;
                        map.remove(&job_id)
                    };
                    if let Some(zp) = removed.as_ref().and_then(|a| a.temp_zip_path.as_ref()) {
                        let _ = std::fs::remove_file(zp);
                    }
                    let duration_ms = removed
                        .map(|a| a.started_at.elapsed().as_millis() as u64)
                        .unwrap_or(0);
                    let err_text = "Lost connection to rclone daemon";
                    let _ = self.db.finish_run(
                        &run_id,
                        "failed",
                        last_bytes,
                        last_files,
                        0.0,
                        peak_speed,
                        duration_ms,
                        Some(err_text),
                    );
                    let next_run = if job.enabled {
                        compute_next_run(&schedule_cron)
                    } else {
                        None
                    };
                    let consecutive_failures = self
                        .db
                        .record_job_outcome(
                            &job_id,
                            "failed",
                            None,
                            next_run.as_deref(),
                            Some(err_text),
                            false,
                            true,
                        )
                        .unwrap_or(1);
                    self.emit_jobs_updated().await;
                    self.handle_failure_redundancy(
                        &job,
                        attempt,
                        consecutive_failures,
                        err_text,
                        next_run.as_deref(),
                    )
                    .await;
                    return;
                }
            }
        }
    }

    async fn handle_failure_redundancy(
        self: &Arc<Self>,
        job: &TransferJob,
        attempt: u32,
        consecutive_failures: u32,
        err_text: &str,
        next_run: Option<&str>,
    ) {
        let settings = self.db.get_settings().unwrap_or_default();
        if attempt < settings.max_retries {
            let base_delay = u64::from(settings.retry_delay_secs.clamp(10, 300));
            let delay_secs = (base_delay.saturating_mul(1u64 << attempt.min(4))).min(600);
            let retry_note = format!(
                "{err_text} — retrying {}/{} in {delay_secs}s",
                attempt + 1,
                settings.max_retries
            );
            let _ = self.db.record_job_outcome(
                &job.id,
                "retrying",
                None,
                next_run,
                Some(&retry_note),
                false,
                false,
            );
            self.emit_jobs_updated().await;

            let sched = Arc::clone(self);
            let job_id = job.id.clone();
            let next_attempt = attempt + 1;
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(delay_secs)).await;
                let _ = sched.daemon.ensure_running().await;
                if let Ok(Some(fresh_job)) = sched.db.get_job(&job_id) {
                    if !sched.is_running(&job_id).await {
                        let _ = sched.trigger_job_attempt(fresh_job, next_attempt).await;
                    }
                }
            });
            return;
        }

        // Retries exhausted — notify user clearly
        self.send_os_notification(
            &format!("Backup failed: {}", job.name),
            err_text,
        )
        .await;

        // Optional Plugin: Failure & Stale-Job Watchdog escalates repeated failures (respects failure_threshold setting)
        let threshold: u32 = self
            .plugins
            .get_setting("alerts-watchdog", "failure_threshold")
            .await
            .and_then(|v| v.parse().ok())
            .unwrap_or(2)
            .clamp(1, 5);
        if consecutive_failures >= threshold && self.plugins.is_enabled("stale-job-watchdog").await {
            let alert = format!(
                "{} has failed {} times in a row. Last error: {}",
                job.name, consecutive_failures, err_text
            );
            self.send_os_notification("Watchdog Alert: Repeated Backup Failure", &alert)
                .await;
            self.plugins
                .dispatch_hook(
                    "on_watchdog_alert",
                    serde_json::json!({
                        "jobId": job.id,
                        "jobName": job.name,
                        "status": "watchdog_alert",
                        "consecutiveFailures": consecutive_failures,
                        "error": err_text
                    }),
                )
                .await;
        }
    }

    /// Background tick to check due scheduled jobs.
    /// Respects metered/cellular network and low-battery guards on mobile to protect battery & data quotas.
    pub async fn tick_scheduled_jobs(self: &Arc<Self>) {
        let settings = self.db.get_settings().unwrap_or_default();
        {
            let power = self.power_state.read().await;
            if settings.pause_on_metered && power.metered {
                return;
            }
            if !power.charging {
                if let Some(pct) = power.battery_pct {
                    if pct < 15 {
                        return;
                    }
                }
            }
        }

        let jobs = match self.db.list_jobs() {
            Ok(j) => j,
            Err(_) => return,
        };
        let now = Utc::now();

        for job in jobs {
            if !job.enabled || job.schedule_cron.trim().is_empty() {
                continue;
            }
            if self.is_running(&job.id).await {
                continue;
            }

            let is_due = match &job.next_run_at {
                Some(ts) => match DateTime::parse_from_rfc3339(ts) {
                    Ok(dt) => dt.with_timezone(&Utc) <= now,
                    Err(_) => {
                        if let Some(next) = compute_next_run(&job.schedule_cron) {
                            let _ = self.db.set_job_next_run(&job.id, Some(&next));
                        }
                        false
                    }
                },
                None => {
                    if let Some(next) = compute_next_run(&job.schedule_cron) {
                        let _ = self.db.set_job_next_run(&job.id, Some(&next));
                    }
                    false
                }
            };

            if is_due {
                let _ = self.trigger_job(job).await;
            }
        }
    }
}

/// Validates a cron expression (empty = manual-only) and returns its next local RFC3339 run time.
pub fn validate_cron(expr: &str) -> Result<Option<String>, String> {
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    compute_next_run(trimmed)
        .map(Some)
        .ok_or_else(|| format!("Invalid cron schedule expression: '{trimmed}'"))
}

/// Normalizes 5-field standard POSIX cron (`min hour dom mon dow`, where Sunday = 0 or 7)
/// into the 6-field Quartz cron (`sec min hour dom mon dow`) expected by the `cron` crate,
/// and evaluates in the device's LOCAL timezone so "Daily (02:00)" runs at 02:00 local time.
pub fn compute_next_run(expr: &str) -> Option<String> {
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    let normalized = match parts.len() {
        5 => {
            let dow = convert_posix_dow(parts[4]);
            format!("0 {} {} {} {} {}", parts[0], parts[1], parts[2], parts[3], dow)
        }
        6 | 7 => trimmed.to_string(),
        _ => return None,
    };
    let schedule = Schedule::from_str(&normalized).ok()?;
    schedule
        .upcoming(Local)
        .next()
        .map(|dt| dt.to_rfc3339())
}

/// Converts POSIX day-of-week tokens (0/7 = Sun, 1 = Mon .. 6 = Sat) into named weekdays
/// so the Rust `cron` crate (which uses 1 = Sun .. 7 = Sat) evaluates them accurately.
fn convert_posix_dow(field: &str) -> String {
    if field == "*" || field == "?" || field.starts_with("*/") {
        return field.to_string();
    }
    field
        .split(',')
        .map(|segment| {
            let (base, step) = match segment.split_once('/') {
                Some((b, s)) => (b, Some(s)),
                None => (segment, None),
            };
            let converted_base = if let Some((start, end)) = base.split_once('-') {
                format!("{}-{}", map_dow_atom(start), map_dow_atom(end))
            } else {
                map_dow_atom(base)
            };
            match step {
                Some(s) => format!("{converted_base}/{s}"),
                None => converted_base,
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn map_dow_atom(atom: &str) -> String {
    match atom.trim() {
        "0" | "7" => "SUN".into(),
        "1" => "MON".into(),
        "2" => "TUE".into(),
        "3" => "WED".into(),
        "4" => "THU".into(),
        "5" => "FRI".into(),
        "6" => "SAT".into(),
        other => other.to_string(),
    }
}

fn format_human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if bytes == 0 {
        return "0 B".into();
    }
    let mut val = bytes as f64;
    let mut idx = 0;
    while val >= 1024.0 && idx < UNITS.len() - 1 {
        val /= 1024.0;
        idx += 1;
    }
    if val >= 100.0 {
        format!("{val:.0} {}", UNITS[idx])
    } else if val >= 10.0 {
        format!("{val:.1} {}", UNITS[idx])
    } else {
        format!("{val:.2} {}", UNITS[idx])
    }
}
