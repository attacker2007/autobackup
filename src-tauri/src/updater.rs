use crate::engine::rcd::RcloneDaemon;
use crate::models::{UpdateInfo, UpdateProgress};
use crate::scheduler::JobScheduler;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use tokio::io::AsyncWriteExt;
use tokio::sync::RwLock;

const RELEASES_API_URL: &str =
    "https://api.github.com/repos/attacker2007/autobackup/releases/latest";
const RELEASES_HTML_URL: &str = "https://github.com/attacker2007/autobackup/releases";

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

pub struct UpdateManager {
    progress: RwLock<UpdateProgress>,
    busy: AtomicBool,
}

impl UpdateManager {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            progress: RwLock::new(UpdateProgress::default()),
            busy: AtomicBool::new(false),
        })
    }

    pub async fn status(&self) -> UpdateProgress {
        self.progress.read().await.clone()
    }

    async fn set_progress(&self, app: Option<&AppHandle>, next: UpdateProgress) {
        {
            let mut guard = self.progress.write().await;
            *guard = next.clone();
        }
        if let Some(handle) = app {
            let _ = handle.emit("update:status", &next);
        }
    }

    pub async fn check_for_updates(&self, app: Option<&AppHandle>) -> Result<UpdateInfo, String> {
        let current = env!("CARGO_PKG_VERSION").to_string();
        if !self.busy.load(Ordering::SeqCst) {
            self.set_progress(
                app,
                UpdateProgress {
                    stage: "checking".into(),
                    current_version: current.clone(),
                    ..Default::default()
                },
            )
            .await;
        }

        let client = reqwest::Client::builder()
            .user_agent("AutoBackup-Updater/3.0")
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|e| e.to_string())?;

        let resp = match client.get(RELEASES_API_URL).send().await {
            Ok(r) => r,
            Err(e) => {
                let msg = format!("Could not check for updates: {e}");
                if !self.busy.load(Ordering::SeqCst) {
                    self.set_progress(
                        app,
                        UpdateProgress {
                            stage: "error".into(),
                            current_version: current,
                            message: Some(msg.clone()),
                            ..Default::default()
                        },
                    )
                    .await;
                }
                return Err(msg);
            }
        };

        if !resp.status().is_success() {
            let info = UpdateInfo {
                has_update: false,
                current_version: current.clone(),
                latest_version: current.clone(),
                release_url: RELEASES_HTML_URL.into(),
                download_url: None,
                release_notes: String::new(),
            };
            if !self.busy.load(Ordering::SeqCst) {
                self.set_progress(
                    app,
                    UpdateProgress {
                        stage: "up_to_date".into(),
                        current_version: current,
                        ..Default::default()
                    },
                )
                .await;
            }
            return Ok(info);
        }

        let body: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
        let tag = body
            .get("tag_name")
            .and_then(|v| v.as_str())
            .unwrap_or(&current);
        let latest = tag.trim_start_matches('v').to_string();
        let release_url = body
            .get("html_url")
            .and_then(|v| v.as_str())
            .unwrap_or(RELEASES_HTML_URL)
            .to_string();
        let release_notes = body
            .get("body")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        let download_url = select_platform_asset(&body);
        let has_update = is_newer_semver(&latest, &current);

        let info = UpdateInfo {
            has_update,
            current_version: current.clone(),
            latest_version: latest.clone(),
            release_url: release_url.clone(),
            download_url: download_url.clone(),
            release_notes: release_notes.clone(),
        };

        if !self.busy.load(Ordering::SeqCst) {
            self.set_progress(
                app,
                UpdateProgress {
                    stage: if has_update {
                        "available".into()
                    } else {
                        "up_to_date".into()
                    },
                    current_version: current,
                    latest_version: Some(latest),
                    release_url: Some(release_url),
                    download_url,
                    release_notes: Some(release_notes),
                    ..Default::default()
                },
            )
            .await;
        }

        Ok(info)
    }

    /// Downloads the latest GitHub release installer in the background, waits for active
    /// transfers to finish (unless `force` is true), silently installs, and auto-restarts the app.
    pub async fn download_and_install(
        self: &Arc<Self>,
        app: AppHandle,
        daemon: Arc<RcloneDaemon>,
        scheduler: Arc<JobScheduler>,
        force: bool,
    ) -> Result<(), String> {
        if self
            .busy
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Ok(());
        }

        let res = self
            .download_and_install_inner(app.clone(), daemon, scheduler, force)
            .await;

        if let Err(ref err) = res {
            let current = env!("CARGO_PKG_VERSION").to_string();
            let prev = self.progress.read().await.clone();
            self.set_progress(
                Some(&app),
                UpdateProgress {
                    stage: "error".into(),
                    current_version: current,
                    latest_version: prev.latest_version,
                    release_url: prev.release_url,
                    download_url: prev.download_url,
                    release_notes: prev.release_notes,
                    message: Some(err.clone()),
                    ..Default::default()
                },
            )
            .await;
        }
        self.busy.store(false, Ordering::SeqCst);
        res
    }

    async fn download_and_install_inner(
        &self,
        app: AppHandle,
        daemon: Arc<RcloneDaemon>,
        scheduler: Arc<JobScheduler>,
        force: bool,
    ) -> Result<(), String> {
        let info = self.check_for_updates(Some(&app)).await?;
        if !info.has_update {
            return Ok(());
        }
        let download_url = info
            .download_url
            .clone()
            .ok_or_else(|| "No compatible installer found in the latest GitHub release".to_string())?;

        let filename = download_url
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("autobackup-update.bin");
        let base_temp = app
            .path()
            .app_cache_dir()
            .unwrap_or_else(|_| std::env::temp_dir());
        let update_dir = base_temp.join("autobackup-updates");
        std::fs::create_dir_all(&update_dir)
            .map_err(|e| format!("Failed to create temp update folder: {e}"))?;
        let dest_path = update_dir.join(filename);
        let part_path = update_dir.join(format!("{filename}.part"));

        let client = reqwest::Client::builder()
            .user_agent("AutoBackup-Updater/3.0")
            .timeout(Duration::from_secs(600))
            .build()
            .map_err(|e| e.to_string())?;

        let mut resp = client
            .get(&download_url)
            .send()
            .await
            .map_err(|e| format!("Failed to download update: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!(
                "GitHub update download returned HTTP {}",
                resp.status()
            ));
        }

        let total_bytes = resp.content_length().unwrap_or(0);
        let mut downloaded_bytes = 0u64;
        let mut file = tokio::fs::File::create(&part_path)
            .await
            .map_err(|e| format!("Failed to create installer file: {e}"))?;

        let mut last_emit = Instant::now() - Duration::from_secs(1);
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| format!("Download interrupted: {e}"))?
        {
            file.write_all(&chunk)
                .await
                .map_err(|e| format!("Failed writing update file: {e}"))?;
            downloaded_bytes += chunk.len() as u64;

            if last_emit.elapsed() >= Duration::from_millis(250) {
                last_emit = Instant::now();
                let percent = if total_bytes > 0 {
                    (downloaded_bytes as f64 / total_bytes as f64) * 100.0
                } else {
                    0.0
                };
                self.set_progress(
                    Some(&app),
                    UpdateProgress {
                        stage: "downloading".into(),
                        current_version: info.current_version.clone(),
                        latest_version: Some(info.latest_version.clone()),
                        downloaded_bytes,
                        total_bytes,
                        percent,
                        message: None,
                        release_url: Some(info.release_url.clone()),
                        download_url: Some(download_url.clone()),
                        release_notes: Some(info.release_notes.clone()),
                    },
                )
                .await;
            }
        }

        file.flush().await.map_err(|e| e.to_string())?;
        drop(file);

        if downloaded_bytes == 0 || (total_bytes > 0 && downloaded_bytes != total_bytes) {
            let _ = std::fs::remove_file(&part_path);
            return Err("Downloaded update file was incomplete".into());
        }

        if dest_path.exists() {
            let _ = std::fs::remove_file(&dest_path);
        }
        std::fs::rename(&part_path, &dest_path)
            .map_err(|e| format!("Failed to finalize downloaded installer: {e}"))?;

        // Never interrupt an active transfer unless user explicitly clicked "Restart Now"
        if !force && !scheduler.active_job_ids().await.is_empty() {
            self.set_progress(
                Some(&app),
                UpdateProgress {
                    stage: "waiting_for_jobs".into(),
                    current_version: info.current_version.clone(),
                    latest_version: Some(info.latest_version.clone()),
                    downloaded_bytes,
                    total_bytes: total_bytes.max(downloaded_bytes),
                    percent: 100.0,
                    message: Some("Update downloaded — waiting for active transfers to finish".into()),
                    release_url: Some(info.release_url.clone()),
                    download_url: Some(download_url.clone()),
                    release_notes: Some(info.release_notes.clone()),
                },
            )
            .await;

            let wait_start = Instant::now();
            while !scheduler.active_job_ids().await.is_empty() {
                if wait_start.elapsed() > Duration::from_secs(30 * 60) {
                    return Ok(());
                }
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
        }

        #[cfg(target_os = "android")]
        {
            // On Android, keep the app alive and hand off the downloaded APK path to MainActivity's
            // FileProvider + ACTION_VIEW package installer bridge (handles REQUEST_INSTALL_PACKAGES).
            let apk_path = dest_path.to_string_lossy().to_string();
            self.set_progress(
                Some(&app),
                UpdateProgress {
                    stage: "ready_to_install".into(),
                    current_version: info.current_version.clone(),
                    latest_version: Some(info.latest_version.clone()),
                    downloaded_bytes,
                    total_bytes: total_bytes.max(downloaded_bytes),
                    percent: 100.0,
                    message: Some("Update downloaded — launching Android installer...".into()),
                    release_url: Some(info.release_url.clone()),
                    download_url: Some(apk_path),
                    release_notes: Some(info.release_notes.clone()),
                },
            )
            .await;
            return Ok(());
        }

        #[cfg(not(target_os = "android"))]
        {
            self.set_progress(
                Some(&app),
                UpdateProgress {
                    stage: "restarting".into(),
                    current_version: info.current_version.clone(),
                    latest_version: Some(info.latest_version.clone()),
                    downloaded_bytes,
                    total_bytes: total_bytes.max(downloaded_bytes),
                    percent: 100.0,
                    message: Some("Installing update and restarting AutoBackup...".into()),
                    release_url: Some(info.release_url.clone()),
                    download_url: Some(download_url.clone()),
                    release_notes: Some(info.release_notes.clone()),
                },
            )
            .await;

            // Gracefully shut down rclone daemon before replacing binaries
            daemon.shutdown().await;
            tokio::time::sleep(Duration::from_millis(400)).await;

            launch_installer_and_relaunch(&dest_path)?;

            // Exit current app so installer can replace files and relaunch cleanly
            app.exit(0);
            Ok(())
        }
    }
}

fn select_platform_asset(release: &serde_json::Value) -> Option<String> {
    let assets = release.get("assets")?.as_array()?;
    let wanted_ext = if cfg!(target_os = "windows") {
        ".exe"
    } else if cfg!(target_os = "macos") {
        ".dmg"
    } else if cfg!(target_os = "android") {
        ".apk"
    } else {
        return None;
    };

    // On macOS, prefer matching architecture (aarch64 vs x64) if multiple DMGs exist
    let preferred_arch = if cfg!(target_arch = "aarch64") {
        "aarch64"
    } else {
        "x64"
    };

    let mut fallback: Option<String> = None;
    for asset in assets {
        let Some(name) = asset.get("name").and_then(|v| v.as_str()) else {
            continue;
        };
        if !name.ends_with(wanted_ext) {
            continue;
        }
        let Some(url) = asset
            .get("browser_download_url")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
        else {
            continue;
        };

        let lower = name.to_lowercase();
        if lower.contains(preferred_arch)
            || (cfg!(target_arch = "aarch64") && lower.contains("arm64"))
        {
            return Some(url);
        }
        if fallback.is_none() {
            fallback = Some(url);
        }
    }
    fallback
}

fn launch_installer_and_relaunch(installer_path: &Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;

        let current_exe: PathBuf = std::env::current_exe()
            .unwrap_or_else(|_| PathBuf::from("AutoBackup.exe"));
        let installer_esc = installer_path.to_string_lossy().replace('\'', "''");
        let exe_esc = current_exe.to_string_lossy().replace('\'', "''");

        // Detached hidden PowerShell runner: waits for app exit, runs NSIS silently (/S), then relaunches app
        let script = format!(
            "Start-Sleep -Milliseconds 1500; \
             Start-Process -FilePath '{installer_esc}' -ArgumentList '/S' -Wait; \
             if (Test-Path '{exe_esc}') {{ Start-Process -FilePath '{exe_esc}' }}"
        );

        std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-WindowStyle",
                "Hidden",
                "-Command",
                &script,
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("Failed to launch background installer: {e}"))?;
        Ok(())
    }

    #[cfg(target_os = "macos")]
    {
        let dmg = installer_path.to_string_lossy().replace('\'', "'\\''");
        let script = format!(
            "sleep 1.5; \
             MOUNT_DIR=$(mktemp -d); \
             hdiutil attach '{dmg}' -nobrowse -quiet -mountpoint \"$MOUNT_DIR\" && \
             cp -R \"$MOUNT_DIR\"/*.app /Applications/ && \
             hdiutil detach \"$MOUNT_DIR\" -quiet; \
             open -a AutoBackup"
        );
        std::process::Command::new("sh")
            .args(["-c", &script])
            .spawn()
            .map_err(|e| format!("Failed to launch macOS updater: {e}"))?;
        Ok(())
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = installer_path;
        Err("Silent self-update is only supported on Windows and macOS; please install the downloaded package manually.".into())
    }
}

pub fn is_newer_semver(latest: &str, current: &str) -> bool {
    let parse = |s: &str| -> [u32; 4] {
        let mut nums = s
            .trim_start_matches('v')
            .split(|c| c == '.' || c == '-')
            .filter_map(|p| p.parse::<u32>().ok());
        [
            nums.next().unwrap_or(0),
            nums.next().unwrap_or(0),
            nums.next().unwrap_or(0),
            nums.next().unwrap_or(0),
        ]
    };
    parse(latest) > parse(current)
}
