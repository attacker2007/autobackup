use crate::models::{
    ActiveTransferItem, CreateCryptInput, DaemonStatus, DryRunResult, IntegrityResult, LiveStats,
    TransferJob,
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
            .arg("4")
            .arg("--retries")
            .arg("10")
            .arg("--low-level-retries")
            .arg("20")
            .arg("--retries-sleep")
            .arg("5s")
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

    pub async fn about_remote(&self, name: &str) -> Result<(Option<u64>, Option<u64>), String> {
        self.ensure_running().await?;
        let res = self
            .rpc("operations/about", json!({ "fs": format!("{}:", name.trim()) }))
            .await?;
        let used = res.get("used").and_then(|v| v.as_u64());
        let total = res.get("total").and_then(|v| v.as_u64());
        Ok((used, total))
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

        std::fs::write(&self.config_path, merged)
            .map_err(|e| format!("Failed to write merged rclone.conf: {e}"))?;
        Ok(imported_count)
    }

    // ── Transfers & Live Stats ────────────────────────────────────────────────

    pub async fn start_job(&self, job: &TransferJob) -> Result<u64, String> {
        self.ensure_running().await?;
        let mut config_override = json!({
            "Transfers": job.transfers,
            "Checkers": job.checkers,
        });
        if !job.bw_limit.trim().is_empty() {
            config_override["BwLimit"] = json!(job.bw_limit.trim());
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

        let payload = json!({
            "srcFs": job.source_fs(),
            "dstFs": job.dest_fs(),
            "_async": true,
            "_group": format!("job/{}", job.id),
            "_config": config_override
        });

        let res = self.rpc(job.mode.rcd_endpoint(), payload).await?;
        res.get("jobid")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| "rclone did not return a jobid".into())
    }

    /// Previews what a copy/sync/move job will transfer or delete without modifying any files.
    pub async fn dry_run_job(&self, job: &TransferJob) -> Result<DryRunResult, String> {
        let mut cmd = Command::new(&self.binary_path);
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

    /// Verifies remote integrity against source using `rclone check --one-way`.
    pub async fn verify_job_integrity(&self, job: &TransferJob) -> Result<IntegrityResult, String> {
        let mut cmd = Command::new(&self.binary_path);
        cmd.arg("check")
            .arg(job.source_fs())
            .arg(job.dest_fs())
            .arg("--config")
            .arg(&self.config_path)
            .arg("--one-way")
            .arg("--fast-list")
            .arg("--use-mmap")
            .stdin(Stdio::null())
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

    async fn obscure_secret(&self, plain: &str) -> Result<String, String> {
        let mut cmd = Command::new(&self.binary_path);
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

    pub async fn group_stats(&self, job_id: &str) -> Option<(u64, u64, f64)> {
        let res = self
            .rpc("core/stats", json!({ "group": format!("job/{job_id}") }))
            .await
            .ok()?;
        let bytes = res.get("bytes").and_then(|v| v.as_u64()).unwrap_or(0);
        let transfers = res.get("transfers").and_then(|v| v.as_u64()).unwrap_or(0);
        let speed = res.get("speed").and_then(|v| v.as_f64()).unwrap_or(0.0);
        Some((bytes, transfers, speed))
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

fn write_remote_to_ini(
    path: &Path,
    name: &str,
    provider_type: &str,
    params: &HashMap<String, String>,
) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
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
    let existing = std::fs::read_to_string(path).unwrap_or_default();
    let updated = remove_ini_section(&existing, name);
    std::fs::write(path, updated).map_err(|e| format!("Failed to update rclone.conf: {e}"))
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
