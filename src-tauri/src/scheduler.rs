use crate::db::Database;
use crate::engine::rcd::RcloneDaemon;
use crate::models::{TransferJob, TransferRun};
use crate::plugins::PluginHost;
use chrono::{DateTime, Local, Utc};
use cron::Schedule;
use std::collections::HashMap;
use std::str::FromStr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;
use uuid::Uuid;

struct ActiveRun {
    rcd_job_id: u64,
    run_id: String,
    started_at: Instant,
    peak_speed_bps: f64,
}

pub struct JobScheduler {
    db: Arc<Database>,
    daemon: Arc<RcloneDaemon>,
    plugins: Arc<PluginHost>,
    active: Mutex<HashMap<String, ActiveRun>>,
}

impl JobScheduler {
    pub fn new(
        db: Arc<Database>,
        daemon: Arc<RcloneDaemon>,
        plugins: Arc<PluginHost>,
    ) -> Arc<Self> {
        Arc::new(Self {
            db,
            daemon,
            plugins,
            active: Mutex::new(HashMap::new()),
        })
    }

    pub async fn active_job_ids(&self) -> Vec<String> {
        let map = self.active.lock().await;
        map.keys().cloned().collect()
    }

    pub async fn is_running(&self, job_id: &str) -> bool {
        let map = self.active.lock().await;
        map.contains_key(job_id)
    }

    /// Triggers a job immediately (manual or scheduled) and monitors it asynchronously.
    pub async fn trigger_job(self: &Arc<Self>, job: TransferJob) -> Result<String, String> {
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

        let rcd_job_id = self.daemon.start_job(&job).await?;
        let run_id = Uuid::new_v4().to_string();
        let now_str = Utc::now().to_rfc3339();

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
        let next_run = compute_next_run(&job.schedule_cron);
        let _ = self.db.update_job_status(
            &job.id,
            "running",
            Some(&now_str),
            next_run.as_deref(),
        );

        {
            let mut map = self.active.lock().await;
            map.insert(
                job.id.clone(),
                ActiveRun {
                    rcd_job_id,
                    run_id: run_id.clone(),
                    started_at: Instant::now(),
                    peak_speed_bps: 0.0,
                },
            );
        }

        self.plugins
            .dispatch_hook(
                "on_job_start",
                serde_json::json!({
                    "jobId": job.id,
                    "jobName": job.name,
                    "runId": run_id,
                    "mode": job.mode.as_str()
                }),
            )
            .await;

        // Spawn lightweight watcher for this specific job
        let scheduler = Arc::clone(self);
        let job_id = job.id.clone();
        let job_name = job.name.clone();
        let schedule_cron = job.schedule_cron.clone();

        tokio::spawn(async move {
            scheduler
                .watch_job_completion(job_id, job_name, schedule_cron, run_id, rcd_job_id)
                .await;
        });

        Ok(run.id)
    }

    pub async fn stop_job(&self, job_id: &str) -> Result<(), String> {
        let removed = {
            let mut map = self.active.lock().await;
            map.remove(job_id)
        };
        if let Some(active) = removed {
            let _ = self.daemon.stop_job(active.rcd_job_id).await;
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
            let _ = self.db.update_job_status(job_id, "cancelled", None, None);
            Ok(())
        } else {
            Err("Job is not currently running".into())
        }
    }

    async fn watch_job_completion(
        &self,
        job_id: String,
        job_name: String,
        schedule_cron: String,
        run_id: String,
        rcd_job_id: u64,
    ) {
        let mut last_bytes = 0u64;
        let mut last_files = 0u64;
        let mut peak_speed = 0.0f64;

        loop {
            tokio::time::sleep(Duration::from_millis(1200)).await;

            // Check if cancelled externally
            {
                let map = self.active.lock().await;
                if !map.contains_key(&job_id) {
                    return;
                }
            }

            if let Some((bytes, files, speed)) = self.daemon.group_stats(&job_id).await {
                last_bytes = bytes;
                last_files = files;
                if speed > peak_speed {
                    peak_speed = speed;
                }
                let mut map = self.active.lock().await;
                if let Some(a) = map.get_mut(&job_id) {
                    a.peak_speed_bps = peak_speed;
                }
            }

            match self.daemon.job_status(rcd_job_id).await {
                Ok(status) => {
                    let finished = status
                        .get("finished")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    if finished {
                        let success = status
                            .get("success")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                        let err_msg = status
                            .get("error")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                            .map(|s| s.to_string());

                        let started = {
                            let mut map = self.active.lock().await;
                            map.remove(&job_id).map(|a| a.started_at)
                        };
                        let duration_ms = started
                            .map(|s| s.elapsed().as_millis() as u64)
                            .unwrap_or(0);
                        let avg_speed = if duration_ms > 0 {
                            (last_bytes as f64) / (duration_ms as f64 / 1000.0)
                        } else {
                            0.0
                        };

                        let final_status = if success { "success" } else { "failed" };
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

                        let next_run = compute_next_run(&schedule_cron);
                        let _ = self.db.update_job_status(
                            &job_id,
                            final_status,
                            None,
                            next_run.as_deref(),
                        );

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
                                    "bytesTransferred": last_bytes,
                                    "filesTransferred": last_files,
                                    "error": err_msg
                                }),
                            )
                            .await;
                        return;
                    }
                }
                Err(_) => {
                    // Daemon might have restarted; fail gracefully so watchdog/scheduler can retry next cycle
                    let started = {
                        let mut map = self.active.lock().await;
                        map.remove(&job_id).map(|a| a.started_at)
                    };
                    let duration_ms = started
                        .map(|s| s.elapsed().as_millis() as u64)
                        .unwrap_or(0);
                    let _ = self.db.finish_run(
                        &run_id,
                        "failed",
                        last_bytes,
                        last_files,
                        0.0,
                        peak_speed,
                        duration_ms,
                        Some("Lost connection to rclone daemon"),
                    );
                    let _ = self.db.update_job_status(&job_id, "failed", None, None);
                    return;
                }
            }
        }
    }

    /// Background tick called every 15s to check due scheduled jobs.
    pub async fn tick_scheduled_jobs(self: &Arc<Self>) {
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
                Some(ts) => DateTime::parse_from_rfc3339(ts)
                    .map(|dt| dt.with_timezone(&Utc) <= now)
                    .unwrap_or(false),
                None => {
                    // Compute and persist next_run_at if missing
                    if let Some(next) = compute_next_run(&job.schedule_cron) {
                        let _ = self
                            .db
                            .update_job_status(&job.id, &job.last_status, None, Some(&next));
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

/// Normalizes 5-field standard cron (min hour dom mon dow) into 6-field (sec min hour dom mon dow)
/// expected by the `cron` crate, and evaluates in the device's LOCAL timezone so "Daily (02:00)"
/// runs at 02:00 local time rather than 02:00 UTC.
pub fn compute_next_run(expr: &str) -> Option<String> {
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = match trimmed.split_whitespace().count() {
        5 => format!("0 {trimmed}"),
        _ => trimmed.to_string(),
    };
    let schedule = Schedule::from_str(&normalized).ok()?;
    schedule
        .upcoming(Local)
        .next()
        .map(|dt| dt.to_rfc3339())
}
