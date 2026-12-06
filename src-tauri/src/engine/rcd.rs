use crate::models::{
    ActiveTransferItem, CreateCryptInput, DaemonStatus, DryRunResult, IntegrityResult, LiveStats,
    RemoteEntry, TransferJob,
};
use base64::Engine as _;
use rand::Rng;
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::process::{Child, Command};
use tokio::sync::Mutex;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Debug, Clone, Default)]
pub struct GroupStats {
    pub bytes: u64,
    pub transfers: u64,
    pub speed: f64,
    pub errors: u64,
    pub last_error: Option<String>,
    pub fatal_error: bool,
}

#[derive(Debug, Clone, Default)]
pub struct TransferEstimate {
    pub files_to_transfer: u64,
    pub bytes_to_transfer: u64,
    pub deletes: u64,
    pub listed: u64,
    pub checks: u64,
    pub errors: u64,
    pub last_error: Option<String>,
}

struct DaemonInner {
    child: Option<Child>,
    port: u16,
    auth_header: String,
    started_at: Option<Instant>,
    restart_count: u32,
    rclone_version: Option<String>,
}

pub struct RcloneDaemon {
    binary_path: PathBuf,
    config_path: PathBuf,
    client: Client,
    inner: Mutex<DaemonInner>,
}

impl RcloneDaemon {
    pub fn new(config_path: PathBuf, resource_dir: Option<PathBuf>) -> Arc<Self> {
        let binary_path = resolve_rclone_binary(resource_dir.as_deref());
        let client = Client::builder()
            .timeout(Duration::from_secs(30))
            .pool_max_idle_per_host(8)
            .build()
            .expect("Failed to build HTTP client");

        Arc::new(Self {
            binary_path,
            config_path,
            client,
            inner: Mutex::new(DaemonInner {
                child: None,
                port: 0,
                auth_header: String::new(),
                started_at: None,
                restart_count: 0,
                rclone_version: None,
            }),
        })
    }

    pub fn config_path(&self) -> &Path {
        &self.config_path
    }

    pub fn binary_path(&self) -> &Path {
        &self.binary_path
    }

    pub async fn start(&self) -> Result<(), String> {
        if let Some(parent) = self.config_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if !self.config_path.exists() {
            let _ = std::fs::write(&self.config_path, "");
        }

        let port = find_free_port()?;
        let pass: String = rand::thread_rng()
            .sample_iter(&rand::distributions::Alphanumeric)
            .take(32)
            .map(char::from)
            .collect();
        let auth_raw = format!("autobackup:{pass}");
        let auth_header = format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode(auth_raw)
        );

        let mut cmd = Command::new(&self.binary_path);
        apply_rclone_env(&mut cmd, &self.config_path);
        let mt_streams = if cfg!(target_os = "android") { "2" } else { "4" };
        let io_timeout = if cfg!(target_os = "android") { "60s" } else { "2m" };
        cmd.arg("rcd")
            .arg("--rc-addr")
            .arg(format!("127.0.0.1:{port}"))
            .arg("--rc-user")
            .arg("autobackup")
            .arg("--rc-pass")
            .arg(&pass)
            .arg("--config")
            .arg(&self.config_path)
            // High-speed, low-memory tuning
            .arg("--use-mmap")
            .arg("--buffer-size")
            .arg("16M")
            .arg("--fast-list")
            .arg("--multi-thread-streams")
            .arg(mt_streams)
            .arg("--retries")
            .arg("10")
            .arg("--low-level-retries")
            .arg("12")
            .arg("--retries-sleep")
            .arg("5s")
            .arg("--timeout")
            .arg(io_timeout)
            .arg("--contimeout")
            .arg("20s")
            .arg("--rc-job-expire-duration")
            .arg("10m")
            .arg("--stats")
            .arg("1s")
            .arg("--log-level")
            .arg("NOTICE")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        #[cfg(target_os = "windows")]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let child = cmd.spawn().map_err(|e| {
            format!(
                "Failed to spawn rclone rcd at '{}': {e}",
                self.binary_path.display()
            )
        })?;

        {
            let mut inner = self.inner.lock().await;
            if let Some(mut old) = inner.child.take() {
                let _ = old.kill().await;
            }
            inner.child = Some(child);
            inner.port = port;
            inner.auth_header = auth_header;
            inner.started_at = Some(Instant::now());
        }

        // Wait for rcd to become responsive (up to 5s)
        for _ in 0..25 {
            tokio::time::sleep(Duration::from_millis(200)).await;
            if self.rpc("rc/noop", json!({})).await.is_ok() {
                if let Ok(ver) = self.rpc("core/version", json!({})).await {
                    let mut inner = self.inner.lock().await;
                    inner.rclone_version = ver
                        .get("version")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string());
                }
                return Ok(());
            }
        }

        Err("rclone rcd started but did not respond to health check in time".into())
    }

    pub async fn ensure_running(&self) -> Result<(), String> {
        let needs_restart = {
            let mut inner = self.inner.lock().await;
            match inner.child.as_mut() {
                None => true,
                Some(child) => match child.try_wait() {
                    Ok(Some(_)) => true,
                    Ok(None) => false,
                    Err(_) => true,
                },
            }
        };

        if needs_restart {
            {
                let mut inner = self.inner.lock().await;
                if inner.started_at.is_some() {
                    inner.restart_count = inner.restart_count.saturating_add(1);
                }
            }
            self.start().await?;
        }
        Ok(())
    }

    pub async fn shutdown(&self) {
        let _ = self.rpc("core/quit", json!({})).await;
        let mut inner = self.inner.lock().await;
        if let Some(mut child) = inner.child.take() {
            let _ = child.kill().await;
        }
    }

    pub async fn status(&self) -> DaemonStatus {
        let online = self.rpc("rc/noop", json!({})).await.is_ok();
        let inner = self.inner.lock().await;
        DaemonStatus {
            online,
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            rclone_version: inner.rclone_version.clone(),
            config_path: self.config_path.to_string_lossy().to_string(),
            uptime_seconds: inner
                .started_at
                .map(|t| t.elapsed().as_secs())
                .unwrap_or(0),
            restart_count: inner.restart_count,
            platform: std::env::consts::OS.to_string(),
        }
    }

    pub async fn rpc(&self, endpoint: &str, payload: Value) -> Result<Value, String> {
        let (port, auth_header) = {
            let inner = self.inner.lock().await;
            if inner.port == 0 {
                return Err("rclone daemon is not initialized".into());
            }
            (inner.port, inner.auth_header.clone())
        };

        let url = format!("http://127.0.0.1:{port}/{endpoint}");
        let resp = self
            .client
            .post(&url)
            .header("Authorization", auth_header)
            .json(&payload)
            .send()
            .await
            .map_err(|e| format!("RPC {endpoint} network error: {e}"))?;

        let status = resp.status();
        let body: Value = resp
            .json()
            .await
            .unwrap_or_else(|_| json!({ "error": "Invalid JSON response" }));

        if !status.is_success() {
            let msg = body
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("Unknown rclone RPC error");
            return Err(format!("RPC {endpoint} failed ({status}): {msg}"));
        }

        Ok(body)
    }

    // ── Remotes / Services ────────────────────────────────────────────────────

    pub async fn list_remotes(&self) -> Result<Vec<(String, String)>, String> {
        if self.ensure_running().await.is_ok() {
            if let Ok(dump) = self.rpc("config/dump", json!({})).await {
                let mut remotes = Vec::new();
                if let Some(obj) = dump.as_object() {
                    for (name, cfg) in obj {
                        let ptype = cfg
                            .get("type")
                            .and_then(|v| v.as_str())
                            .unwrap_or("unknown")
                            .to_string();
                        remotes.push((name.clone(), ptype));
                    }
                }
                remotes.sort_by(|a, b| a.0.cmp(&b.0));
                return Ok(remotes);
            }
        }
        // Fallback: parse rclone.conf directly so services remain visible even if daemon is offline
        Ok(parse_remotes_from_ini(&self.config_path))
    }

    pub async fn create_remote(
        &self,
        name: &str,
        provider_type: &str,
        parameters: HashMap<String, String>,
    ) -> Result<(), String> {
        let clean_name = name.trim();
        let clean_type = provider_type.trim();
        if self.ensure_running().await.is_ok() {
            if self
                .rpc(
                    "config/create",
                    json!({
                        "name": clean_name,
                        "type": clean_type,
                        "parameters": parameters,
                        "opt": { "nonInteractive": true }
                    }),
                )
                .await
                .is_ok()
            {
                return Ok(());
            }
        }
        // Fallback: write directly to rclone.conf so adding a service works reliably on Android & desktop
        write_remote_to_ini(&self.config_path, clean_name, clean_type, &parameters)
    }

    pub async fn delete_remote(&self, name: &str) -> Result<(), String> {
        let clean_name = name.trim();
        if self.ensure_running().await.is_ok() {
            if self.rpc("config/delete", json!({ "name": clean_name })).await.is_ok() {
                return Ok(());
            }
        }
        delete_remote_from_ini(&self.config_path, clean_name)
    }

    pub async fn rename_remote(&self, old_name: &str, new_name: &str) -> Result<(), String> {
        let old_clean = old_name.trim().trim_end_matches(':');
        let new_clean = new_name.trim().trim_end_matches(':');
        if old_clean.is_empty() || new_clean.is_empty() {
            return Err("Service name cannot be empty".into());
        }
        if old_clean == new_clean {
            return Ok(());
        }
        if !new_clean
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
        {
            return Err(
                "Service name may only contain letters, numbers, '-', '_', and '.'".into(),
            );
        }

        rename_remote_in_ini(&self.config_path, old_clean, new_clean)?;
        Ok(())
    }

    pub async fn about_remote(&self, name: &str) -> Result<(Option<u64>, Option<u64>), String> {
        self.ensure_running().await?;
        let res = self
            .rpc("operations/about", json!({ "fs": format!("{}:", name.trim()) }))
            .await?;
        let used = res.get("used").and_then(|v| v.as_u64());
        let total = res.get("total").and_then(|v| v.as_u64());
        Ok((used, total))
    }

    /// Returns fresh available free bytes on a destination (cloud remote or local path) if supported.
    /// Runs an uncached `rclone about --json` query (falling back to RPC) and reconciles `free`
    /// with `total - used` so freed space is immediately recognized.
    pub async fn about_dest_free(&self, dest_remote: &str, dest_path: &str) -> Option<u64> {
        let is_local = dest_remote.trim().is_empty() || dest_remote.eq_ignore_ascii_case("local");
        let fs = if is_local {
            let norm = normalize_local_path(dest_path);
            let mut p = PathBuf::from(&norm);
            while !p.exists() {
                if !p.pop() {
                    break;
                }
            }
            if !p.exists() {
                return None;
            }
            p.to_string_lossy().to_string()
        } else {
            format!("{}:", dest_remote.trim().trim_end_matches(':'))
        };

        // Prefer a fresh CLI `rclone about --json` so we never read stale cached quota from rcd
        let mut cmd = Command::new(&self.binary_path);
        apply_rclone_env(&mut cmd, &self.config_path);
        cmd.arg("about")
            .arg(&fs)
            .arg("--json")
            .arg("--config")
            .arg(&self.config_path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(target_os = "windows")]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let res = match cmd.output().await {
            Ok(out) if out.status.success() => serde_json::from_slice::<Value>(&out.stdout).ok(),
            _ => None,
        };

        let res = match res {
            Some(v) => v,
            None => {
                self.ensure_running().await.ok()?;
                self.rpc("operations/about", json!({ "fs": fs })).await.ok()?
            }
        };

        let free_field = res.get("free").and_then(|v| v.as_u64());
        let computed_free = match (
            res.get("total").and_then(|v| v.as_u64()),
            res.get("used").and_then(|v| v.as_u64()),
        ) {
            (Some(total), Some(used)) => Some(total.saturating_sub(used)),
            _ => None,
        };

        match (free_field, computed_free) {
            (Some(f), Some(c)) => Some(f.max(c)),
            (Some(f), None) => Some(f),
            (None, Some(c)) => Some(c),
            (None, None) => None,
        }
    }

    /// Returns the existing size (in bytes) of a single file on the destination, if it already exists.
    /// Used so overwriting an existing archive doesn't falsely require 2x free space.
    pub async fn dest_file_size(
        &self,
        dest_remote: &str,
        dest_path: &str,
        filename: &str,
    ) -> Option<u64> {
        let is_local = dest_remote.trim().is_empty() || dest_remote.eq_ignore_ascii_case("local");
        if is_local {
            let p = PathBuf::from(normalize_local_path(dest_path)).join(filename);
            return std::fs::metadata(p).ok().map(|m| m.len());
        }
        self.ensure_running().await.ok()?;
        let clean_remote = dest_remote.trim().trim_end_matches(':');
        let clean_dir = dest_path.trim().trim_start_matches('/').trim_end_matches('/');
        let rel = if clean_dir.is_empty() {
            filename.to_string()
        } else {
            format!("{clean_dir}/{filename}")
        };
        let res = self
            .rpc(
                "operations/stat",
                json!({
                    "fs": format!("{clean_remote}:"),
                    "remote": rel
                }),
            )
            .await
            .ok()?;
        res.get("item")
            .and_then(|i| i.get("Size"))
            .and_then(|v| v.as_i64())
            .filter(|&n| n > 0)
            .map(|n| n as u64)
    }

    /// Fast pre-flight dry-run that returns exact planned files, bytes, and deletes.
    pub async fn estimate_transfer(
        &self,
        job: &TransferJob,
        filter_preset: &str,
    ) -> Result<TransferEstimate, String> {
        let is_local_src =
            job.source_remote.trim().is_empty() || job.source_remote.eq_ignore_ascii_case("local");
        let src_fs = if is_local_src {
            normalize_local_path(&job.source_path)
        } else {
            job.source_fs()
        };

        let subcmd = if is_local_src && Path::new(&src_fs).is_file() {
            match job.mode {
                crate::models::TransferMode::Move => "move",
                _ => "copy",
            }
        } else {
            job.mode.as_str()
        };

        let mut cmd = Command::new(&self.binary_path);
        apply_rclone_env(&mut cmd, &self.config_path);
        cmd.arg(subcmd)
            .arg(&src_fs)
            .arg(job.dest_fs())
            .arg("--config")
            .arg(&self.config_path)
            .arg("--dry-run")
            .arg("--fast-list")
            .arg("--use-mmap")
            .arg("--checkers")
            .arg(job.checkers.clamp(4, 32).to_string())
            .arg("--use-json-log")
            .arg("--stats=999h")
            .arg("--stats-log-level=NOTICE");

        for pat in rclone_exclude_rules(filter_preset) {
            cmd.arg("--exclude").arg(pat);
        }

        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(target_os = "windows")]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let output = cmd
            .output()
            .await
            .map_err(|e| format!("Pre-flight estimate failed: {e}"))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!(
                "Pre-flight check failed: {}",
                stderr.lines().last().unwrap_or("unknown error")
            ));
        }

        let stderr = String::from_utf8_lossy(&output.stderr);
        let mut estimate = TransferEstimate::default();
        for line in stderr.lines() {
            let trimmed = line.trim();
            if !trimmed.starts_with('{') {
                continue;
            }
            if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
                if let Some(stats) = v.get("stats") {
                    estimate.bytes_to_transfer = stats
                        .get("totalBytes")
                        .or_else(|| stats.get("bytes"))
                        .and_then(|x| x.as_u64())
                        .unwrap_or(estimate.bytes_to_transfer);
                    estimate.files_to_transfer = stats
                        .get("totalTransfers")
                        .or_else(|| stats.get("transfers"))
                        .and_then(|x| x.as_u64())
                        .unwrap_or(estimate.files_to_transfer);
                    estimate.deletes = stats
                        .get("deletes")
                        .and_then(|x| x.as_u64())
                        .unwrap_or(estimate.deletes);
                    estimate.listed = stats
                        .get("listed")
                        .and_then(|x| x.as_u64())
                        .unwrap_or(estimate.listed);
                    estimate.checks = stats
                        .get("checks")
                        .and_then(|x| x.as_u64())
                        .unwrap_or(estimate.checks);
                    estimate.errors = stats
                        .get("errors")
                        .and_then(|x| x.as_u64())
                        .unwrap_or(estimate.errors);
                    if let Some(le) = stats
                        .get("lastError")
                        .and_then(|x| x.as_str())
                        .filter(|s| !s.trim().is_empty())
                    {
                        estimate.last_error = Some(le.to_string());
                    }
                }
            }
        }

        if estimate.errors > 0 {
            return Err(estimate.last_error.unwrap_or_else(|| {
                format!("Pre-flight check encountered {} error(s)", estimate.errors)
            }));
        }

        Ok(estimate)
    }

    /// Lightweight probe used when a provider does not support `operations/about`
    pub async fn probe_remote(&self, name: &str) -> Result<(), String> {
        self.ensure_running().await?;
        self.rpc(
            "operations/list",
            json!({
                "fs": format!("{}:", name.trim()),
                "remote": "",
                "opt": { "noModTime": true, "noMimeType": true, "dirsOnly": true }
            }),
        )
        .await?;
        Ok(())
    }

    /// Starts an interactive OAuth token generation via `rclone authorize <provider>`
    pub async fn authorize_oauth(&self, provider_type: &str) -> Result<String, String> {
        let mut cmd = Command::new(&self.binary_path);
        apply_rclone_env(&mut cmd, &self.config_path);
        cmd.arg("authorize")
            .arg(provider_type.trim())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(target_os = "windows")]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let output = cmd
            .output()
            .await
            .map_err(|e| format!("Failed to run rclone authorize: {e}"))?;

        let stdout = String::from_utf8_lossy(&output.stdout);
        // Extract JSON token between ---> and <--- markers
        if let Some(start) = stdout.find("--->") {
            let rest = &stdout[start + 4..];
            if let Some(end) = rest.find("<---") {
                return Ok(rest[..end].trim().to_string());
            }
        }
        // Fallback: look for JSON object containing access_token
        for line in stdout.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('{') && trimmed.ends_with('}') && trimmed.contains("access_token")
            {
                return Ok(trimmed.to_string());
            }
        }

        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(format!(
            "OAuth authorization did not return a token. {}",
            stderr.lines().last().unwrap_or("")
        ))
    }

    pub async fn import_rclone_conf(&self, source_path: &Path) -> Result<usize, String> {
        let content = std::fs::read_to_string(source_path)
            .map_err(|e| format!("Could not read config file: {e}"))?;
        let existing = std::fs::read_to_string(&self.config_path).unwrap_or_default();

        // Parse INI sections and merge without duplicating existing remote names
        let existing_sections = extract_section_names(&existing);
        let mut merged = existing;
        if !merged.is_empty() && !merged.ends_with('\n') {
            merged.push('\n');
        }

        let mut imported_count = 0usize;
        let mut current_section: Option<String> = None;
        let mut skip_section = false;

        for line in content.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('[') && trimmed.ends_with(']') {
                let sec = trimmed[1..trimmed.len() - 1].trim().to_string();
                skip_section = existing_sections.contains(&sec);
                current_section = Some(sec);
                if !skip_section {
                    imported_count += 1;
                    merged.push('\n');
                    merged.push_str(line);
                    merged.push('\n');
                }
            } else if current_section.is_some() && !skip_section {
                merged.push_str(line);
                merged.push('\n');
            }
        }

        backup_conf_file(&self.config_path);
        std::fs::write(&self.config_path, merged)
            .map_err(|e| format!("Failed to write merged rclone.conf: {e}"))?;
        Ok(imported_count)
    }

    // ── Transfers & Live Stats ────────────────────────────────────────────────

    pub async fn start_job(
        &self,
        job: &TransferJob,
        run_id: &str,
        filter_preset: &str,
        override_bw_limit: Option<&str>,
        override_dst_filename: Option<&str>,
    ) -> Result<u64, String> {
        self.ensure_running().await?;
        let eff_transfers = if cfg!(target_os = "android") {
            job.transfers.clamp(1, 4)
        } else {
            job.transfers
        };
        let eff_checkers = if cfg!(target_os = "android") {
            job.checkers.clamp(1, 8)
        } else {
            job.checkers
        };
        let mut config_override = json!({
            "Transfers": eff_transfers,
            "Checkers": eff_checkers,
        });
        let effective_bw = override_bw_limit
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                let b = job.bw_limit.trim();
                if b.is_empty() { None } else { Some(b) }
            });
        if let Some(bw) = effective_bw {
            config_override["BwLimit"] = json!(bw);
        }
        if !job.backup_dir.trim().is_empty() {
            let stamp = chrono::Utc::now().format("%Y-%m-%d_%H%M").to_string();
            let bdir = job.backup_dir.trim().trim_end_matches('/');
            let full_backup_dir = if job.dest_remote.trim().is_empty()
                || job.dest_remote.eq_ignore_ascii_case("local")
            {
                format!("{bdir}/{stamp}")
            } else {
                format!("{}:{}/{stamp}", job.dest_remote.trim(), bdir.trim_start_matches('/'))
            };
            config_override["BackupDir"] = json!(full_backup_dir);
        }

        let is_local_source = job.source_remote.trim().is_empty()
            || job.source_remote.eq_ignore_ascii_case("local");
        let normalized_src = if is_local_source {
            normalize_local_path(&job.source_path)
        } else {
            job.source_path.clone()
        };

        // Support syncing/copying/moving a single local file via operations/copyfile or operations/movefile
        // (rclone's sync/* endpoints require a directory and fail with HTTP 500 on a single file)
        if is_local_source && Path::new(&normalized_src).is_file() {
            let src_path = Path::new(&normalized_src);
            let parent = src_path
                .parent()
                .map(|p| p.to_string_lossy().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| ".".into());
            let file_name = src_path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .ok_or_else(|| "Invalid source file name".to_string())?;

            let dst_name = override_dst_filename
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.to_string())
                .unwrap_or_else(|| file_name.clone());
            let endpoint = match job.mode {
                crate::models::TransferMode::Move => "operations/movefile",
                _ => "operations/copyfile",
            };
            let payload = json!({
                "srcFs": parent,
                "srcRemote": file_name,
                "dstFs": job.dest_fs(),
                "dstRemote": dst_name,
                "_async": true,
                "_group": format!("run/{run_id}"),
                "_config": config_override
            });
            let res = self.rpc(endpoint, payload).await?;
            return res
                .get("jobid")
                .and_then(|v| v.as_u64())
                .ok_or_else(|| "rclone did not return a jobid".into());
        }

        let mut payload = json!({
            "srcFs": if is_local_source { normalized_src } else { job.source_fs() },
            "dstFs": job.dest_fs(),
            "_async": true,
            "_group": format!("run/{run_id}"),
            "_config": config_override
        });

        let excludes = rclone_exclude_rules(filter_preset);
        if !excludes.is_empty() {
            payload["_filter"] = json!({
                "ExcludeRule": excludes
            });
        }

        let res = self.rpc(job.mode.rcd_endpoint(), payload).await?;
        res.get("jobid")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| "rclone did not return a jobid".into())
    }

    /// Verifies that a cloud remote exists and (when path is non-empty and daemon is online)
    /// that the specified remote path/file exists before establishing a transfer job.
    pub async fn check_remote_path_exists(&self, remote: &str, path: &str) -> Result<(), String> {
        let clean_remote = remote.trim().trim_end_matches(':');
        let remotes = self.list_remotes().await?;
        if !remotes.iter().any(|(name, _)| name == clean_remote) {
            return Err(format!(
                "Source service '{clean_remote}' is not connected. Add it in Services first."
            ));
        }

        let clean_path = path.trim().trim_start_matches('/');
        if clean_path.is_empty() {
            return Ok(());
        }

        if self.ensure_running().await.is_ok() {
            let stat_res = self
                .rpc(
                    "operations/stat",
                    json!({
                        "fs": format!("{clean_remote}:"),
                        "remote": clean_path
                    }),
                )
                .await;

            match stat_res {
                Ok(val) => {
                    if val.get("item").map(|v| v.is_null()).unwrap_or(true) {
                        return Err(format!(
                            "Source path '{clean_remote}:{clean_path}' does not exist."
                        ));
                    }
                    return Ok(());
                }
                Err(err) => {
                    let lower = err.to_lowercase();
                    if lower.contains("not found") || lower.contains("doesn't exist") {
                        return Err(format!(
                            "Source path '{clean_remote}:{clean_path}' does not exist."
                        ));
                    }
                    // Fallback: check via operations/list if backend doesn't support stat
                    if let Err(list_err) = self
                        .rpc(
                            "operations/list",
                            json!({
                                "fs": format!("{clean_remote}:"),
                                "remote": clean_path,
                                "opt": { "noModTime": true, "noMimeType": true }
                            }),
                        )
                        .await
                    {
                        let l_lower = list_err.to_lowercase();
                        if l_lower.contains("not found") || l_lower.contains("doesn't exist") {
                            return Err(format!(
                                "Source path '{clean_remote}:{clean_path}' does not exist."
                            ));
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Previews what a copy/sync/move job will transfer or delete without modifying any files.
    pub async fn dry_run_job(&self, job: &TransferJob) -> Result<DryRunResult, String> {
        let mut cmd = Command::new(&self.binary_path);
        apply_rclone_env(&mut cmd, &self.config_path);
        cmd.arg(job.mode.as_str())
            .arg(job.source_fs())
            .arg(job.dest_fs())
            .arg("--config")
            .arg(&self.config_path)
            .arg("--dry-run")
            .arg("--fast-list")
            .arg("--use-mmap")
            .arg("--log-level")
            .arg("NOTICE")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(target_os = "windows")]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let output = cmd
            .output()
            .await
            .map_err(|e| format!("Failed to run dry-run preview: {e}"))?;

        let stderr = String::from_utf8_lossy(&output.stderr);
        let mut notices = Vec::new();
        let mut files_to_transfer = 0u64;

        for line in stderr.lines() {
            let trimmed = line.trim();
            if trimmed.contains("Skipped ") || trimmed.contains("NOTICE:") {
                if trimmed.contains("Skipped copy")
                    || trimmed.contains("Skipped move")
                    || trimmed.contains("Skipped delete")
                    || trimmed.contains("Skipped update")
                {
                    files_to_transfer += 1;
                }
                if notices.len() < 40 {
                    notices.push(trimmed.to_string());
                }
            }
        }

        Ok(DryRunResult {
            files_to_transfer,
            bytes_to_transfer: 0,
            notices,
        })
    }

    /// Verifies remote integrity against source using `rclone check --one-way`,
    /// respecting the active Smart Filters exclusion preset so excluded caches aren't flagged.
    pub async fn verify_job_integrity(
        &self,
        job: &TransferJob,
        filter_preset: &str,
    ) -> Result<IntegrityResult, String> {
        if job.zip_before_upload {
            return Ok(IntegrityResult {
                ok: true,
                differences: 0,
                checked_files: 1,
                summary: "ZIP archive upload is verified automatically by single-file checksum."
                    .into(),
            });
        }
        let mut cmd = Command::new(&self.binary_path);
        apply_rclone_env(&mut cmd, &self.config_path);
        cmd.arg("check")
            .arg(job.source_fs())
            .arg(job.dest_fs())
            .arg("--config")
            .arg(&self.config_path)
            .arg("--one-way")
            .arg("--fast-list")
            .arg("--use-mmap");
        for pat in rclone_exclude_rules(filter_preset) {
            cmd.arg("--exclude").arg(pat);
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(target_os = "windows")]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let output = cmd
            .output()
            .await
            .map_err(|e| format!("Failed to run integrity check: {e}"))?;

        let stderr = String::from_utf8_lossy(&output.stderr);
        let ok = output.status.success();
        let mut differences = 0u64;
        let mut checked_files = 0u64;
        let mut summary = if ok {
            "All files verified cleanly.".to_string()
        } else {
            "Differences or missing files detected.".to_string()
        };

        for line in stderr.lines() {
            if let Some(idx) = line.find("differences found") {
                let prefix = line[..idx].trim();
                if let Some(num) = prefix.split_whitespace().last().and_then(|s| s.parse().ok()) {
                    differences = num;
                }
                summary = line.trim().to_string();
            }
            if let Some(idx) = line.find("matching files") {
                let prefix = line[..idx].trim();
                if let Some(num) = prefix.split_whitespace().last().and_then(|s| s.parse().ok()) {
                    checked_files = num;
                }
            }
        }

        Ok(IntegrityResult {
            ok,
            differences,
            checked_files,
            summary,
        })
    }

    /// Creates a zero-knowledge `rclone crypt` remote wrapping an existing service.
    pub async fn create_crypt_vault(&self, input: &CreateCryptInput) -> Result<(), String> {
        self.ensure_running().await?;
        let obscured_pass = self.obscure_secret(&input.password).await?;
        let mut params = HashMap::new();
        let remote_target = format!(
            "{}:{}",
            input.base_remote.trim().trim_end_matches(':'),
            input.base_path.trim().trim_start_matches('/')
        );
        params.insert("remote".to_string(), remote_target);
        params.insert("password".to_string(), obscured_pass);
        if let Some(salt) = input.salt.as_deref().filter(|s| !s.trim().is_empty()) {
            let obscured_salt = self.obscure_secret(salt).await?;
            params.insert("password2".to_string(), obscured_salt);
        }
        let fname_enc = match input.filename_encryption.as_str() {
            "obfuscate" | "off" => input.filename_encryption.as_str(),
            _ => "standard",
        };
        params.insert("filename_encryption".to_string(), fname_enc.to_string());
        params.insert("directory_name_encryption".to_string(), "true".to_string());

        self.create_remote(&input.name, "crypt", params).await
    }

    /// Uploads or downloads a single file via `rclone copyto` (used by encrypted cloud-config-sync plugin).
    pub async fn copy_single_file(&self, src: &str, dst: &str) -> Result<(), String> {
        let mut cmd = Command::new(&self.binary_path);
        apply_rclone_env(&mut cmd, &self.config_path);
        cmd.arg("copyto")
            .arg(src)
            .arg(dst)
            .arg("--config")
            .arg(&self.config_path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(target_os = "windows")]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let output = cmd
            .output()
            .await
            .map_err(|e| format!("Failed to sync config file: {e}"))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!(
                "Cloud config sync failed: {}",
                stderr.lines().last().unwrap_or("unknown error")
            ));
        }
        Ok(())
    }

    /// Lists folders and files at `remote:path` for the Cloud Explorer & Downloader plugin.
    pub async fn list_remote_entries(
        &self,
        remote: &str,
        path: &str,
    ) -> Result<Vec<RemoteEntry>, String> {
        self.ensure_running().await?;
        let clean_remote = remote.trim().trim_end_matches(':');
        let clean_path = path.trim().trim_start_matches('/').trim_end_matches('/');
        let res = match self
            .rpc(
                "operations/list",
                json!({
                    "fs": format!("{clean_remote}:"),
                    "remote": clean_path,
                    "opt": { "noMimeType": true }
                }),
            )
            .await
        {
            Ok(v) => v,
            Err(err) => {
                let lower = err.to_lowercase();
                if !clean_path.is_empty()
                    && (lower.contains("directory not found") || lower.contains("object not found"))
                {
                    return Err(format!(
                        "Folder '/{clean_path}' does not exist yet on '{clean_remote}'. Run a backup job first or browse Root."
                    ));
                }
                return Err(err);
            }
        };

        let mut entries = Vec::new();
        if let Some(arr) = res.get("list").and_then(|v| v.as_array()) {
            for item in arr {
                let name = item
                    .get("Name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                if name.is_empty() {
                    continue;
                }
                let item_path = item
                    .get("Path")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| {
                        if clean_path.is_empty() {
                            name.clone()
                        } else {
                            format!("{clean_path}/{name}")
                        }
                    });
                let is_dir = item
                    .get("IsDir")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let size = item
                    .get("Size")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0)
                    .max(0) as u64;
                let mod_time = item
                    .get("ModTime")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                entries.push(RemoteEntry {
                    name,
                    path: item_path,
                    is_dir,
                    size,
                    mod_time,
                });
            }
        }

        entries.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        Ok(entries)
    }

    /// Downloads a remote file or folder to a local destination directory.
    pub async fn download_from_remote(
        &self,
        remote: &str,
        remote_path: &str,
        is_dir: bool,
        local_dest: &str,
    ) -> Result<String, String> {
        let clean_remote = remote.trim().trim_end_matches(':');
        let clean_path = remote_path.trim().trim_start_matches('/').trim_end_matches('/');
        let norm_dest = normalize_local_path(local_dest);
        if norm_dest.is_empty() {
            return Err("Local destination folder is required".into());
        }
        let dest_dir = PathBuf::from(&norm_dest);
        std::fs::create_dir_all(&dest_dir)
            .map_err(|e| format!("Cannot create destination folder '{}': {e}", dest_dir.display()))?;

        let leaf = clean_path
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(clean_remote);
        let final_target = dest_dir.join(leaf);
        let src_spec = format!("{clean_remote}:{clean_path}");

        let mut cmd = Command::new(&self.binary_path);
        apply_rclone_env(&mut cmd, &self.config_path);
        if is_dir {
            cmd.arg("copy")
                .arg(&src_spec)
                .arg(&final_target)
                .arg("--config")
                .arg(&self.config_path)
                .arg("--fast-list")
                .arg("--use-mmap");
        } else {
            cmd.arg("copyto")
                .arg(&src_spec)
                .arg(&final_target)
                .arg("--config")
                .arg(&self.config_path);
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(target_os = "windows")]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let output = cmd
            .output()
            .await
            .map_err(|e| format!("Download failed to start: {e}"))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!(
                "Cloud download failed: {}",
                stderr.lines().last().unwrap_or("unknown error")
            ));
        }

        Ok(final_target.to_string_lossy().to_string())
    }

    async fn obscure_secret(&self, plain: &str) -> Result<String, String> {
        let mut cmd = Command::new(&self.binary_path);
        apply_rclone_env(&mut cmd, &self.config_path);
        cmd.arg("obscure")
            .arg(plain)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(target_os = "windows")]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let output = cmd
            .output()
            .await
            .map_err(|e| format!("Failed to obscure secret: {e}"))?;
        if !output.status.success() {
            return Err("rclone obscure failed".into());
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    }

    pub async fn job_status(&self, rcd_job_id: u64) -> Result<Value, String> {
        self.rpc("job/status", json!({ "jobid": rcd_job_id })).await
    }

    pub async fn is_rcd_job_still_running(&self, rcd_job_id: u64) -> Option<bool> {
        let res = self.rpc("job/list", json!({})).await.ok()?;
        let ids = res.get("jobids").and_then(|v| v.as_array())?;
        Some(ids.iter().any(|v| v.as_u64() == Some(rcd_job_id)))
    }

    pub async fn stop_job(&self, rcd_job_id: u64) -> Result<(), String> {
        let _ = self.rpc("job/stop", json!({ "jobid": rcd_job_id })).await;
        Ok(())
    }

    pub async fn set_bw_limit(&self, rate: &str) -> Result<(), String> {
        self.ensure_running().await?;
        let rate_arg = if rate.trim().is_empty() {
            "off"
        } else {
            rate.trim()
        };
        self.rpc("core/bwlimit", json!({ "rate": rate_arg }))
            .await?;
        Ok(())
    }

    pub async fn live_stats(&self, active_job_ids: Vec<String>) -> LiveStats {
        let res = match self.rpc("core/stats", json!({})).await {
            Ok(v) => v,
            Err(_) => {
                return LiveStats {
                    daemon_online: false,
                    active_job_ids,
                    ..Default::default()
                };
            }
        };

        let mut items = Vec::new();
        if let Some(arr) = res.get("transferring").and_then(|v| v.as_array()) {
            for t in arr.iter().take(12) {
                items.push(ActiveTransferItem {
                    name: t
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    size: t.get("size").and_then(|v| v.as_u64()).unwrap_or(0),
                    bytes: t.get("bytes").and_then(|v| v.as_u64()).unwrap_or(0),
                    percentage: t.get("percentage").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    speed: t.get("speed").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    eta: t.get("eta").and_then(|v| v.as_u64()),
                    group: t
                        .get("group")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string()),
                });
            }
        }

        LiveStats {
            daemon_online: true,
            speed_bps: res.get("speed").and_then(|v| v.as_f64()).unwrap_or(0.0),
            bytes_transferred: res.get("bytes").and_then(|v| v.as_u64()).unwrap_or(0),
            total_bytes: res.get("totalBytes").and_then(|v| v.as_u64()).unwrap_or(0),
            transfers_done: res.get("transfers").and_then(|v| v.as_u64()).unwrap_or(0),
            errors: res.get("errors").and_then(|v| v.as_u64()).unwrap_or(0),
            eta_seconds: res.get("eta").and_then(|v| v.as_u64()),
            active_job_ids,
            active_transfers: items,
        }
    }

    pub async fn group_stats(&self, run_id: &str) -> Option<GroupStats> {
        let res = self
            .rpc("core/stats", json!({ "group": format!("run/{run_id}") }))
            .await
            .ok()?;
        let bytes = res.get("bytes").and_then(|v| v.as_u64()).unwrap_or(0);
        let transfers = res.get("transfers").and_then(|v| v.as_u64()).unwrap_or(0);
        let speed = res.get("speed").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let errors = res.get("errors").and_then(|v| v.as_u64()).unwrap_or(0);
        let last_error = res
            .get("lastError")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_string());
        let fatal_error = res
            .get("fatalError")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        Some(GroupStats {
            bytes,
            transfers,
            speed,
            errors,
            last_error,
            fatal_error,
        })
    }
}

fn find_free_port() -> Result<u16, String> {
    let listener =
        TcpListener::bind("127.0.0.1:0").map_err(|e| format!("Failed to allocate port: {e}"))?;
    Ok(listener
        .local_addr()
        .map_err(|e| e.to_string())?
        .port())
}

fn extract_section_names(ini: &str) -> Vec<String> {
    ini.lines()
        .filter_map(|line| {
            let t = line.trim();
            if t.starts_with('[') && t.ends_with(']') {
                Some(t[1..t.len() - 1].trim().to_string())
            } else {
                None
            }
        })
        .collect()
}

fn parse_remotes_from_ini(path: &Path) -> Vec<(String, String)> {
    let content = std::fs::read_to_string(path).unwrap_or_default();
    let mut remotes = Vec::new();
    let mut current: Option<String> = None;
    let mut current_type = "unknown".to_string();

    for line in content.lines() {
        let t = line.trim();
        if t.starts_with('[') && t.ends_with(']') {
            if let Some(name) = current.take() {
                remotes.push((name, current_type));
            }
            current = Some(t[1..t.len() - 1].trim().to_string());
            current_type = "unknown".to_string();
        } else if let Some((k, v)) = t.split_once('=') {
            if k.trim().eq_ignore_ascii_case("type") {
                current_type = v.trim().to_string();
            }
        }
    }
    if let Some(name) = current {
        remotes.push((name, current_type));
    }
    remotes.sort_by(|a, b| a.0.cmp(&b.0));
    remotes
}

fn backup_conf_file(path: &Path) {
    if path.is_file() {
        let bak = path.with_extension("conf.bak");
        let _ = std::fs::copy(path, bak);
    }
}

fn write_remote_to_ini(
    path: &Path,
    name: &str,
    provider_type: &str,
    params: &HashMap<String, String>,
) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    backup_conf_file(path);
    let existing = std::fs::read_to_string(path).unwrap_or_default();
    let mut out = remove_ini_section(&existing, name);
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&format!("\n[{name}]\ntype = {provider_type}\n"));
    for (k, v) in params {
        if !v.trim().is_empty() {
            out.push_str(&format!("{} = {}\n", k.trim(), v.trim()));
        }
    }
    std::fs::write(path, out).map_err(|e| format!("Failed to write rclone.conf: {e}"))
}

fn delete_remote_from_ini(path: &Path, name: &str) -> Result<(), String> {
    backup_conf_file(path);
    let existing = std::fs::read_to_string(path).unwrap_or_default();
    let updated = remove_ini_section(&existing, name);
    std::fs::write(path, updated).map_err(|e| format!("Failed to update rclone.conf: {e}"))
}

pub fn rename_remote_in_ini(path: &Path, old_name: &str, new_name: &str) -> Result<(), String> {
    let existing = std::fs::read_to_string(path)
        .map_err(|e| format!("Could not read rclone.conf: {e}"))?;
    let sections = extract_section_names(&existing);
    if !sections.iter().any(|s| s == old_name) {
        return Err(format!("Service '{old_name}' not found"));
    }
    if sections.iter().any(|s| s == new_name) {
        return Err(format!("A service named '{new_name}' already exists"));
    }

    backup_conf_file(path);
    let old_prefix = format!("{old_name}:");
    let new_prefix = format!("{new_name}:");
    let mut out = String::with_capacity(existing.len());

    for line in existing.lines() {
        let t = line.trim();
        if t.starts_with('[') && t.ends_with(']') {
            let sec = t[1..t.len() - 1].trim();
            if sec == old_name {
                out.push_str(&format!("[{new_name}]\n"));
            } else {
                out.push_str(line);
                out.push('\n');
            }
        } else if let Some((k, v)) = t.split_once('=') {
            // Update crypt remote references pointing to the renamed service
            if k.trim().eq_ignore_ascii_case("remote") && v.trim().starts_with(&old_prefix) {
                let updated_val = v.trim().replacen(&old_prefix, &new_prefix, 1);
                out.push_str(&format!("{} = {updated_val}\n", k.trim()));
            } else {
                out.push_str(line);
                out.push('\n');
            }
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }

    std::fs::write(path, out).map_err(|e| format!("Failed to update rclone.conf: {e}"))
}

fn remove_ini_section(ini: &str, target: &str) -> String {
    let mut out = String::new();
    let mut skipping = false;
    for line in ini.lines() {
        let t = line.trim();
        if t.starts_with('[') && t.ends_with(']') {
            let sec = t[1..t.len() - 1].trim();
            skipping = sec == target;
        }
        if !skipping {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

fn resolve_rclone_binary(resource_dir: Option<&Path>) -> PathBuf {
    let exe_names: &[&str] = if cfg!(target_os = "windows") {
        &["rclone-x86_64-pc-windows-msvc.exe", "rclone.exe"]
    } else if cfg!(target_os = "macos") {
        &[
            "rclone-aarch64-apple-darwin",
            "rclone-x86_64-apple-darwin",
            "rclone",
        ]
    } else if cfg!(target_os = "android") {
        &["librclone.so", "rclone-aarch64-linux-android", "rclone"]
    } else {
        &["rclone-x86_64-unknown-linux-gnu", "rclone"]
    };

    let mut search_dirs: Vec<PathBuf> = Vec::new();

    // On Android 10+, SELinux only permits executing binaries unpacked into nativeLibraryDir (jniLibs)
    #[cfg(target_os = "android")]
    {
        if let Ok(maps) = std::fs::read_to_string("/proc/self/maps") {
            for line in maps.lines() {
                if let Some(idx) = line.find('/') {
                    let lib_path = line[idx..].trim();
                    if lib_path.ends_with("libautobackup_lib.so") {
                        if let Some(dir) = Path::new(lib_path).parent() {
                            search_dirs.push(dir.to_path_buf());
                            break;
                        }
                    }
                }
            }
        }
    }

    if let Some(res) = resource_dir {
        search_dirs.push(res.join("binaries"));
        search_dirs.push(res.to_path_buf());
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            search_dirs.push(dir.to_path_buf());
            search_dirs.push(dir.join("binaries"));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        search_dirs.push(cwd.join("src-tauri").join("binaries"));
        search_dirs.push(cwd.join("binaries"));
        search_dirs.push(cwd.join("bin"));
        if let Some(parent) = cwd.parent() {
            search_dirs.push(parent.join("bin"));
            search_dirs.push(parent.join("src-tauri").join("binaries"));
        }
    }

    for dir in search_dirs {
        for name in exe_names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return candidate;
            }
        }
    }

    // Fallback to system PATH
    PathBuf::from(if cfg!(target_os = "windows") {
        "rclone.exe"
    } else {
        "rclone"
    })
}

/// Configures writable temp/cache/home dirs and Android native DNS + TLS CA certs for rclone.
fn apply_rclone_env(cmd: &mut Command, config_path: &Path) {
    if let Some(base) = config_path.parent() {
        let tmp_dir = base.join("tmp");
        let cache_dir = base.join("cache");
        let _ = std::fs::create_dir_all(&tmp_dir);
        let _ = std::fs::create_dir_all(&cache_dir);
        cmd.env("TMPDIR", &tmp_dir)
            .env("HOME", base)
            .env("XDG_CACHE_HOME", &cache_dir)
            .env("XDG_CONFIG_HOME", base);
    }

    #[cfg(target_os = "android")]
    {
        // Use Android's native Bionic DNS resolver and system CA store
        cmd.env("GODEBUG", "netdns=cgo");
        let cert_dir = if Path::new("/apex/com.android.conscrypt/cacerts").is_dir() {
            "/apex/com.android.conscrypt/cacerts"
        } else {
            "/system/etc/security/cacerts"
        };
        cmd.env("SSL_CERT_DIR", cert_dir);
    }
}

/// Normalizes local filesystem paths across Windows, macOS, and Android.
/// Decodes Android `content://com.android.externalstorage.documents/.../primary%3A...` URIs
/// into real `/storage/emulated/0/...` paths that rclone can read directly.
pub fn normalize_local_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("file://") {
        return percent_decode(rest);
    }
    if trimmed.starts_with("content://") {
        let decoded = percent_decode(trimmed);
        if let Some(idx) = decoded.find("primary:") {
            let rel = decoded[idx + "primary:".len()..].trim_start_matches('/');
            return if rel.is_empty() {
                "/storage/emulated/0".into()
            } else {
                format!("/storage/emulated/0/{rel}")
            };
        }
    }
    trimmed.to_string()
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[derive(Debug, Clone)]
pub struct ZipOptions {
    pub filter_preset: String,   // "dev_full" | "standard" | "off"
    pub compression_level: u32,  // 1 (fast), 6 (balanced), 9 (maximum)
    pub skip_incompressible: bool,
    pub max_workers: usize,      // 1 (eco), 2..4 (gentle), up to 6 (turbo)
}

impl Default for ZipOptions {
    fn default() -> Self {
        Self {
            filter_preset: "off".into(),
            compression_level: 6,
            skip_incompressible: true,
            max_workers: default_gentle_workers(),
        }
    }
}

pub fn default_gentle_workers() -> usize {
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2);
    (cores / 2).clamp(1, 4)
}

pub fn rclone_exclude_rules(filter_preset: &str) -> Vec<&'static str> {
    match filter_preset {
        "dev_full" => vec![
            "node_modules/**",
            ".next/**",
            ".nuxt/**",
            "__pycache__/**",
            ".venv/**",
            "venv/**",
            ".gradle/**",
            "target/debug/**",
            ".DS_Store",
            "Thumbs.db",
            "desktop.ini",
            "*.tmp",
            "*.pyc",
            "~$*",
        ],
        "standard" => vec![
            "node_modules/**",
            ".DS_Store",
            "Thumbs.db",
            "desktop.ini",
            "*.tmp",
            "~$*",
        ],
        _ => Vec::new(),
    }
}

fn should_skip_entry(name: &str, filter_preset: &str) -> bool {
    if filter_preset == "off" {
        return false;
    }
    let common = name == "node_modules"
        || name == ".DS_Store"
        || name == "Thumbs.db"
        || name == "desktop.ini"
        || name.ends_with(".tmp")
        || name.starts_with("~$");
    if common {
        return true;
    }
    if filter_preset == "dev_full" {
        return name == ".next"
            || name == ".nuxt"
            || name == "__pycache__"
            || name == ".venv"
            || name == "venv"
            || name == ".gradle"
            || name.ends_with(".pyc");
    }
    false
}

/// Returns true for file extensions that are already compressed (media, archives, PDFs, Office XML).
/// Storing these with ZIP method 0 (Store) saves ~90% CPU with virtually zero size penalty.
pub fn is_already_compressed(rel_path: &str) -> bool {
    let ext = match rel_path.rsplit('.').next() {
        Some(e) if e.len() <= 6 => e.to_ascii_lowercase(),
        _ => return false,
    };
    matches!(
        ext.as_str(),
        "jpg"
            | "jpeg"
            | "png"
            | "gif"
            | "webp"
            | "avif"
            | "heic"
            | "heif"
            | "mp4"
            | "mkv"
            | "mov"
            | "avi"
            | "webm"
            | "m4v"
            | "mp3"
            | "aac"
            | "ogg"
            | "opus"
            | "flac"
            | "m4a"
            | "zip"
            | "gz"
            | "tgz"
            | "bz2"
            | "xz"
            | "7z"
            | "rar"
            | "zst"
            | "br"
            | "apk"
            | "dmg"
            | "iso"
            | "pdf"
            | "woff"
            | "woff2"
            | "docx"
            | "xlsx"
            | "pptx"
            | "jar"
            | "whl"
    )
}

/// Fast single-pass directory scanner using OS `entry.file_type()` (avoids extra `stat()` syscalls
/// on directories). Returns `(files: Vec<(PathBuf, String, u64)>, total_bytes)`.
pub fn scan_local_dir(
    source_dir: &Path,
    filter_preset: &str,
) -> Result<(Vec<(PathBuf, String, u64)>, u64), String> {
    let mut files: Vec<(PathBuf, String, u64)> = Vec::new();
    let mut total_bytes = 0u64;
    let mut stack = vec![source_dir.to_path_buf()];

    while let Some(dir) = stack.pop() {
        let entries = std::fs::read_dir(&dir)
            .map_err(|e| format!("Failed reading folder '{}': {e}", dir.display()))?;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if should_skip_entry(&name, filter_preset) {
                continue;
            }
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let path = entry.path();
            if ft.is_dir() {
                // Skip Rust target/debug when dev_full is active
                if filter_preset == "dev_full"
                    && name == "debug"
                    && dir.file_name().and_then(|n| n.to_str()) == Some("target")
                {
                    continue;
                }
                stack.push(path);
            } else if ft.is_file() {
                let rel = path
                    .strip_prefix(source_dir)
                    .map_err(|e| e.to_string())?
                    .to_string_lossy()
                    .replace('\\', "/");
                let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                total_bytes = total_bytes.saturating_add(size);
                files.push((path, rel, size));
            }
        }
    }
    Ok((files, total_bytes))
}

/// Estimates total file count and uncompressed bytes of a local directory in a single fast pass.
pub fn estimate_local_dir_bytes(source_dir: &Path, filter_preset: &str) -> (u64, u64) {
    match scan_local_dir(source_dir, filter_preset) {
        Ok((files, bytes)) => (files.len() as u64, bytes),
        Err(_) => (0, 0),
    }
}

/// Convenience wrapper for unit tests and simple callers.
pub fn zip_directory(
    source_dir: &Path,
    dest_zip: &Path,
    skip_smart_filters: bool,
    max_compression: bool,
) -> Result<(u64, u64), String> {
    let opts = ZipOptions {
        filter_preset: if skip_smart_filters {
            "dev_full".into()
        } else {
            "off".into()
        },
        compression_level: if max_compression { 9 } else { 1 },
        skip_incompressible: true,
        max_workers: default_gentle_workers(),
    };
    let (files, _) = scan_local_dir(source_dir, &opts.filter_preset)?;
    zip_files_with_progress(files, dest_zip, &opts, |_, _, _| {})
}

struct CountingWriter<W: std::io::Write> {
    inner: W,
    written: u64,
}

impl<W: std::io::Write> std::io::Write for CountingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.written += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// Compresses a pre-scanned list of files into a standards-compliant ZIP archive using:
/// - **Smart Store (method 0)** for already-compressed files (images/video/audio/archives/PDFs)
/// - **64 KB Streaming Data Descriptor** for stored & large files (>= 4 MB) -> < 2 MB peak RAM
/// - **Bounded parallel compression** (`opts.max_workers`, batch size `workers * 2`) for small/medium
///   compressible files -> 2x–4x faster with gentle, capped CPU and RAM usage.
pub fn zip_files_with_progress<F>(
    files: Vec<(PathBuf, String, u64)>,
    dest_zip: &Path,
    opts: &ZipOptions,
    mut on_progress: F,
) -> Result<(u64, u64), String>
where
    F: FnMut(u64, u64, &str),
{
    use flate2::write::DeflateEncoder;
    use flate2::Compression;
    use std::io::{BufReader, BufWriter, Read, Write};

    struct CentralDirEntry {
        name: Vec<u8>,
        method: u16,
        flags: u16,
        crc32: u32,
        comp_size: u32,
        uncomp_size: u32,
        local_offset: u32,
    }

    const STREAM_THRESHOLD: u64 = 4 * 1024 * 1024; // Stream files >= 4 MB directly to disk

    let total_files = files.len() as u64;
    if let Some(parent) = dest_zip.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create temp zip folder: {e}"))?;
    }
    let mut out = BufWriter::with_capacity(
        256 * 1024,
        std::fs::File::create(dest_zip)
            .map_err(|e| format!("Failed to create zip archive: {e}"))?,
    );

    let mut central_dir: Vec<CentralDirEntry> = Vec::with_capacity(files.len());
    let mut offset: u64 = 0;
    let mut file_count: u64 = 0;
    let mut last_notify = Instant::now() - Duration::from_secs(1);

    let comp_level = Compression::new(opts.compression_level.clamp(1, 9));
    let workers = opts.max_workers.clamp(1, 6);
    let batch_limit = (workers * 2).max(2);

    // Partition into (a) small compressible files for bounded parallel batches and (b) streaming files
    let mut small_batch: Vec<(PathBuf, String)> = Vec::with_capacity(batch_limit);

    let flush_batch = |batch: &mut Vec<(PathBuf, String)>,
                       out: &mut BufWriter<std::fs::File>,
                       central_dir: &mut Vec<CentralDirEntry>,
                       offset: &mut u64,
                       file_count: &mut u64,
                       last_notify: &mut Instant,
                       on_progress: &mut F|
     -> Result<(), String> {
        if batch.is_empty() {
            return Ok(());
        }
        let items = std::mem::take(batch);
        let compressed_items: Vec<Option<(Vec<u8>, String, u32, u32, Vec<u8>)>> =
            if workers <= 1 || items.len() == 1 {
                items
                    .into_iter()
                    .map(|(path, rel)| {
                        let raw = match std::fs::read(&path) {
                            Ok(d) => d,
                            Err(e) => {
                                tracing::warn!("Skipping unreadable file '{}': {e}", path.display());
                                return None;
                            }
                        };
                        let crc = crc32fast::hash(&raw);
                        let uncomp = raw.len() as u32;
                        let mut enc = DeflateEncoder::new(Vec::new(), comp_level);
                        if enc.write_all(&raw).is_err() {
                            return None;
                        }
                        let comp = enc.finish().ok()?;
                        Some((rel.as_bytes().to_vec(), rel, crc, uncomp, comp))
                    })
                    .collect()
            } else {
                std::thread::scope(|s| {
                    let handles: Vec<_> = items
                        .into_iter()
                        .map(|(path, rel)| {
                            s.spawn(move || {
                                let raw = match std::fs::read(&path) {
                                    Ok(d) => d,
                                    Err(e) => {
                                        tracing::warn!(
                                            "Skipping unreadable file '{}': {e}",
                                            path.display()
                                        );
                                        return None;
                                    }
                                };
                                let crc = crc32fast::hash(&raw);
                                let uncomp = raw.len() as u32;
                                let mut enc = DeflateEncoder::new(Vec::new(), comp_level);
                                if enc.write_all(&raw).is_err() {
                                    return None;
                                }
                                let comp = enc.finish().ok()?;
                                Some((rel.as_bytes().to_vec(), rel, crc, uncomp, comp))
                            })
                        })
                        .collect();
                    handles
                        .into_iter()
                        .map(|h| h.join().ok().flatten())
                        .collect()
                })
            };

        for item in compressed_items.into_iter().flatten() {
            let (name_bytes, rel, crc, uncomp_size, compressed) = item;
            let comp_size = compressed.len() as u32;
            let local_offset = *offset as u32;
            let flags: u16 = 0x0800; // UTF-8
            let method: u16 = 8; // Deflate

            let mut hdr = Vec::with_capacity(30 + name_bytes.len());
            hdr.extend_from_slice(&0x04034b50u32.to_le_bytes());
            hdr.extend_from_slice(&20u16.to_le_bytes());
            hdr.extend_from_slice(&flags.to_le_bytes());
            hdr.extend_from_slice(&method.to_le_bytes());
            hdr.extend_from_slice(&0u16.to_le_bytes());
            hdr.extend_from_slice(&0u16.to_le_bytes());
            hdr.extend_from_slice(&crc.to_le_bytes());
            hdr.extend_from_slice(&comp_size.to_le_bytes());
            hdr.extend_from_slice(&uncomp_size.to_le_bytes());
            hdr.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            hdr.extend_from_slice(&0u16.to_le_bytes());
            hdr.extend_from_slice(&name_bytes);

            out.write_all(&hdr).map_err(|e| e.to_string())?;
            out.write_all(&compressed).map_err(|e| e.to_string())?;
            *offset += (hdr.len() + compressed.len()) as u64;

            central_dir.push(CentralDirEntry {
                name: name_bytes,
                method,
                flags,
                crc32: crc,
                comp_size,
                uncomp_size,
                local_offset,
            });
            *file_count += 1;
            if *file_count == total_files || last_notify.elapsed() >= Duration::from_millis(150) {
                *last_notify = Instant::now();
                on_progress(*file_count, total_files, &rel);
            }
        }
        Ok(())
    };

    let mut chunk_buf = vec![0u8; 64 * 1024];

    for (path, rel, size) in files {
        let store_only = opts.skip_incompressible && is_already_compressed(&rel);
        if !store_only && size < STREAM_THRESHOLD {
            small_batch.push((path, rel));
            if small_batch.len() >= batch_limit {
                flush_batch(
                    &mut small_batch,
                    &mut out,
                    &mut central_dir,
                    &mut offset,
                    &mut file_count,
                    &mut last_notify,
                    &mut on_progress,
                )?;
            }
            continue;
        }

        // Flush any pending small batch before streaming this file
        flush_batch(
            &mut small_batch,
            &mut out,
            &mut central_dir,
            &mut offset,
            &mut file_count,
            &mut last_notify,
            &mut on_progress,
        )?;

        // Stream directly in 64 KB chunks using ZIP Data Descriptor (bit 3 = 0x0008) -> < 2 MB RAM
        let file = match std::fs::File::open(&path) {
            Ok(f) => f,
            Err(e) => {
                tracing::warn!("Skipping unreadable file '{}': {e}", path.display());
                continue;
            }
        };
        let mut reader = BufReader::with_capacity(64 * 1024, file);
        let name_bytes = rel.as_bytes().to_vec();
        let local_offset = offset as u32;
        let flags: u16 = 0x0800 | 0x0008; // UTF-8 + Data Descriptor
        let method: u16 = if store_only { 0 } else { 8 };

        let mut hdr = Vec::with_capacity(30 + name_bytes.len());
        hdr.extend_from_slice(&0x04034b50u32.to_le_bytes());
        hdr.extend_from_slice(&20u16.to_le_bytes());
        hdr.extend_from_slice(&flags.to_le_bytes());
        hdr.extend_from_slice(&method.to_le_bytes());
        hdr.extend_from_slice(&0u16.to_le_bytes());
        hdr.extend_from_slice(&0u16.to_le_bytes());
        hdr.extend_from_slice(&0u32.to_le_bytes()); // crc in data descriptor
        hdr.extend_from_slice(&0u32.to_le_bytes()); // comp_size in data descriptor
        hdr.extend_from_slice(&0u32.to_le_bytes()); // uncomp_size in data descriptor
        hdr.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        hdr.extend_from_slice(&0u16.to_le_bytes());
        hdr.extend_from_slice(&name_bytes);
        out.write_all(&hdr).map_err(|e| e.to_string())?;
        offset += hdr.len() as u64;

        let mut hasher = crc32fast::Hasher::new();
        let mut uncomp_bytes = 0u64;
        let comp_bytes: u64;

        if store_only {
            loop {
                let n = reader.read(&mut chunk_buf).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                hasher.update(&chunk_buf[..n]);
                out.write_all(&chunk_buf[..n]).map_err(|e| e.to_string())?;
                uncomp_bytes += n as u64;
            }
            comp_bytes = uncomp_bytes;
        } else {
            let cw = CountingWriter {
                inner: &mut out,
                written: 0,
            };
            let mut enc = DeflateEncoder::new(cw, comp_level);
            loop {
                let n = reader.read(&mut chunk_buf).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                hasher.update(&chunk_buf[..n]);
                enc.write_all(&chunk_buf[..n]).map_err(|e| e.to_string())?;
                uncomp_bytes += n as u64;
            }
            let cw = enc.finish().map_err(|e| e.to_string())?;
            comp_bytes = cw.written;
        }

        let crc = hasher.finalize();
        // Write 16-byte Data Descriptor (PK\x07\x08)
        let mut dd = [0u8; 16];
        dd[0..4].copy_from_slice(&0x08074b50u32.to_le_bytes());
        dd[4..8].copy_from_slice(&crc.to_le_bytes());
        dd[8..12].copy_from_slice(&(comp_bytes as u32).to_le_bytes());
        dd[12..16].copy_from_slice(&(uncomp_bytes as u32).to_le_bytes());
        out.write_all(&dd).map_err(|e| e.to_string())?;
        offset += comp_bytes + 16;

        central_dir.push(CentralDirEntry {
            name: name_bytes,
            method,
            flags,
            crc32: crc,
            comp_size: comp_bytes as u32,
            uncomp_size: uncomp_bytes as u32,
            local_offset,
        });
        file_count += 1;
        if file_count == total_files || last_notify.elapsed() >= Duration::from_millis(150) {
            last_notify = Instant::now();
            on_progress(file_count, total_files, &rel);
        }
    }

    // Flush any remaining small batch
    flush_batch(
        &mut small_batch,
        &mut out,
        &mut central_dir,
        &mut offset,
        &mut file_count,
        &mut last_notify,
        &mut on_progress,
    )?;

    let cd_offset = offset as u32;
    let mut cd_size: u32 = 0;
    for entry in &central_dir {
        let mut cd = Vec::with_capacity(46 + entry.name.len());
        cd.extend_from_slice(&0x02014b50u32.to_le_bytes());
        cd.extend_from_slice(&20u16.to_le_bytes());
        cd.extend_from_slice(&20u16.to_le_bytes());
        cd.extend_from_slice(&entry.flags.to_le_bytes());
        cd.extend_from_slice(&entry.method.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&entry.crc32.to_le_bytes());
        cd.extend_from_slice(&entry.comp_size.to_le_bytes());
        cd.extend_from_slice(&entry.uncomp_size.to_le_bytes());
        cd.extend_from_slice(&(entry.name.len() as u16).to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u32.to_le_bytes());
        cd.extend_from_slice(&entry.local_offset.to_le_bytes());
        cd.extend_from_slice(&entry.name);
        out.write_all(&cd).map_err(|e| e.to_string())?;
        cd_size += cd.len() as u32;
    }

    // End of Central Directory (PK\x05\x06)
    let count16 = central_dir.len().min(u16::MAX as usize) as u16;
    let mut eocd = Vec::with_capacity(22);
    eocd.extend_from_slice(&0x06054b50u32.to_le_bytes());
    eocd.extend_from_slice(&0u16.to_le_bytes());
    eocd.extend_from_slice(&0u16.to_le_bytes());
    eocd.extend_from_slice(&count16.to_le_bytes());
    eocd.extend_from_slice(&count16.to_le_bytes());
    eocd.extend_from_slice(&cd_size.to_le_bytes());
    eocd.extend_from_slice(&cd_offset.to_le_bytes());
    eocd.extend_from_slice(&0u16.to_le_bytes());
    out.write_all(&eocd).map_err(|e| e.to_string())?;
    out.flush().map_err(|e| e.to_string())?;
    drop(out);

    let zip_bytes = std::fs::metadata(dest_zip).map(|m| m.len()).unwrap_or(0);
    Ok((file_count, zip_bytes))
}
