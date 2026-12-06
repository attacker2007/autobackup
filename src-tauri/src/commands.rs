use crate::db::Database;
use crate::engine::nearby::{
    encrypt_full_bundle, import_plugins_from_bundle, FullConfigPayload, NearbyManager,
};
use crate::engine::oauth::run_pkce_oauth;
use crate::engine::pairing::{export_pairing_bundle, import_pairing_bundle};
use crate::engine::rcd::{normalize_local_path, RcloneDaemon};
use crate::engine::session::SessionManager;
use crate::models::{
    AnalyticsSummary, AppSettings, CatalogPlugin, CreateCryptInput, CreateJobInput,
    CreateRemoteInput, DaemonStatus, DryRunResult, FullSyncResult, IntegrityResult, LiveStats,
    LocalDirListing, LocalEntry, NearbyDevice, NearbyShareInfo, PairingExport, PeerDeviceStats,
    PkceOAuthInput, PluginManifest, RemoteEntry, ServiceRemote, SessionHealth, TaskProgress,
    TransferJob, TransferRun, UpdateInfo, UpdateProgress,
};
use crate::plugins::PluginHost;
use crate::scheduler::{compute_next_run, validate_cron, DevicePowerState, JobScheduler};
use crate::updater::UpdateManager;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{AppHandle, State};

pub struct AppState {
    pub db: Arc<Database>,
    pub daemon: Arc<RcloneDaemon>,
    pub sessions: Arc<SessionManager>,
    pub scheduler: Arc<JobScheduler>,
    pub plugins: Arc<PluginHost>,
    pub updater: Arc<UpdateManager>,
    pub nearby: Arc<NearbyManager>,
}

// ── Daemon & Live Stats ───────────────────────────────────────────────────────

#[tauri::command]
pub async fn get_daemon_status(state: State<'_, AppState>) -> Result<DaemonStatus, String> {
    Ok(state.daemon.status().await)
}

#[tauri::command]
pub async fn restart_daemon(state: State<'_, AppState>) -> Result<DaemonStatus, String> {
    state.daemon.shutdown().await;
    state.daemon.start().await?;
    Ok(state.daemon.status().await)
}

#[tauri::command]
pub async fn get_live_stats(state: State<'_, AppState>) -> Result<LiveStats, String> {
    let active_ids = state.scheduler.active_job_ids().await;
    Ok(state.daemon.live_stats(active_ids).await)
}

// ── Multi-Service Transfer Jobs ───────────────────────────────────────────────

#[tauri::command]
pub async fn list_jobs(state: State<'_, AppState>) -> Result<Vec<TransferJob>, String> {
    state.scheduler.reconcile_schedules().await;
    state.db.list_jobs()
}

async fn validate_and_normalize_job_input(
    state: &State<'_, AppState>,
    input: &mut CreateJobInput,
) -> Result<(), String> {
    if input.name.trim().is_empty() {
        return Err("Job name is required".into());
    }

    let is_local_src = input.source_remote.trim().is_empty()
        || input.source_remote.eq_ignore_ascii_case("local");
    let is_local_dst = input.dest_remote.trim().is_empty()
        || input.dest_remote.eq_ignore_ascii_case("local");

    if is_local_src {
        let normalized = normalize_local_path(&input.source_path);
        if normalized.is_empty() {
            return Err("Source path is required for local endpoints".into());
        }
        let path = std::path::Path::new(&normalized);
        if !path.exists() {
            return Err(format!(
                "Source path does not exist: '{normalized}'. Please choose an existing file or folder."
            ));
        }
        std::fs::metadata(path).map_err(|e| {
            format!("Cannot read source path '{normalized}': {e}. Check storage permissions.")
        })?;
        input.source_path = normalized;
    } else {
        state
            .daemon
            .check_remote_path_exists(&input.source_remote, &input.source_path)
            .await?;
    }

    if is_local_dst && !input.dest_path.trim().is_empty() {
        input.dest_path = normalize_local_path(&input.dest_path);
    } else if !is_local_dst && input.dest_path.trim().is_empty() {
        let task_folder = input.name.trim().replace(['\\', ':', '*', '?', '"', '<', '>', '|'], "_");
        input.dest_path = format!("/AutoBackup/{task_folder}");
    }

    Ok(())
}

#[tauri::command]
pub async fn create_job(
    state: State<'_, AppState>,
    mut input: CreateJobInput,
) -> Result<TransferJob, String> {
    validate_and_normalize_job_input(&state, &mut input).await?;
    let validated_next = validate_cron(&input.schedule_cron)?;
    let next_run = if input.enabled { validated_next } else { None };
    state.db.create_job(input, next_run)
}

#[tauri::command]
pub async fn update_job(
    state: State<'_, AppState>,
    id: String,
    mut input: CreateJobInput,
) -> Result<TransferJob, String> {
    validate_and_normalize_job_input(&state, &mut input).await?;
    let validated_next = validate_cron(&input.schedule_cron)?;
    let next_run = if input.enabled { validated_next } else { None };
    state.db.update_job(&id, input, next_run)
}

/// Cross-platform local file & folder browser (works reliably on Android, Windows, macOS, Linux).
#[tauri::command]
pub async fn list_local_entries(path: Option<String>) -> Result<LocalDirListing, String> {
    let roots = discover_local_roots();
    let requested = path
        .as_deref()
        .map(normalize_local_path)
        .filter(|s| !s.is_empty());

    let dir_path = match requested {
        Some(p) => PathBuf::from(p),
        None => roots
            .first()
            .map(|r| PathBuf::from(&r.path))
            .unwrap_or_else(|| PathBuf::from(".")),
    };

    if !dir_path.is_dir() {
        return Err(format!(
            "Folder does not exist or cannot be accessed: {}",
            dir_path.display()
        ));
    }

    let read_dir = std::fs::read_dir(&dir_path).map_err(|e| {
        format!(
            "Cannot open '{}': {e}. On Android, grant All Files Access in App Settings.",
            dir_path.display()
        )
    })?;

    let mut entries = Vec::new();
    for entry in read_dir.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };
        entries.push(LocalEntry {
            name,
            path: entry.path().to_string_lossy().to_string(),
            is_dir: meta.is_dir(),
            size: if meta.is_file() { meta.len() } else { 0 },
        });
    }

    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    let parent_path = dir_path.parent().and_then(|p| {
        let s = p.to_string_lossy().to_string();
        if s.is_empty() || s == dir_path.to_string_lossy() {
            None
        } else {
            Some(s)
        }
    });

    Ok(LocalDirListing {
        current_path: dir_path.to_string_lossy().to_string(),
        parent_path,
        roots,
        entries,
    })
}

fn discover_local_roots() -> Vec<LocalEntry> {
    let mut roots = Vec::new();

    #[cfg(target_os = "android")]
    {
        for (label, p) in [
            ("Internal Storage", "/storage/emulated/0"),
            ("Downloads", "/storage/emulated/0/Download"),
            ("Camera / DCIM", "/storage/emulated/0/DCIM"),
            ("Documents", "/storage/emulated/0/Documents"),
            ("Pictures", "/storage/emulated/0/Pictures"),
        ] {
            if std::path::Path::new(p).is_dir() {
                roots.push(LocalEntry {
                    name: label.into(),
                    path: p.into(),
                    is_dir: true,
                    size: 0,
                });
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        if let Ok(profile) = std::env::var("USERPROFILE") {
            if std::path::Path::new(&profile).is_dir() {
                roots.push(LocalEntry {
                    name: "Home".into(),
                    path: profile,
                    is_dir: true,
                    size: 0,
                });
            }
        }
        for drive in b'C'..=b'Z' {
            let p = format!("{}:\\", drive as char);
            if std::path::Path::new(&p).is_dir() {
                roots.push(LocalEntry {
                    name: format!("{}:", drive as char),
                    path: p,
                    is_dir: true,
                    size: 0,
                });
            }
        }
    }

    #[cfg(not(any(target_os = "android", target_os = "windows")))]
    {
        if let Ok(home) = std::env::var("HOME") {
            if std::path::Path::new(&home).is_dir() {
                roots.push(LocalEntry {
                    name: "Home".into(),
                    path: home,
                    is_dir: true,
                    size: 0,
                });
            }
        }
        roots.push(LocalEntry {
            name: "/".into(),
            path: "/".into(),
            is_dir: true,
            size: 0,
        });
    }

    roots
}

#[tauri::command]
pub async fn toggle_job(
    state: State<'_, AppState>,
    id: String,
    enabled: bool,
) -> Result<(), String> {
    let job = state
        .db
        .get_job(&id)?
        .ok_or_else(|| format!("Job not found: {id}"))?;
    let next_run = if enabled {
        compute_next_run(&job.schedule_cron)
    } else {
        None
    };
    state.db.toggle_job(&id, enabled, next_run)
}

#[tauri::command]
pub async fn delete_job(state: State<'_, AppState>, id: String) -> Result<(), String> {
    if state.scheduler.is_running(&id).await {
        let _ = state.scheduler.stop_job(&id).await;
    }
    state.db.delete_job(&id)
}

#[tauri::command]
pub async fn run_job_now(state: State<'_, AppState>, id: String) -> Result<String, String> {
    let job = state
        .db
        .get_job(&id)?
        .ok_or_else(|| format!("Job not found: {id}"))?;
    state.scheduler.trigger_job(job).await
}

#[tauri::command]
pub async fn stop_job_now(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.scheduler.stop_job(&id).await
}

#[tauri::command]
pub async fn preview_job(state: State<'_, AppState>, id: String) -> Result<DryRunResult, String> {
    let job = state
        .db
        .get_job(&id)?
        .ok_or_else(|| format!("Job not found: {id}"))?;
    state.daemon.dry_run_job(&job).await
}

#[tauri::command]
pub async fn verify_job_integrity(
    state: State<'_, AppState>,
    id: String,
) -> Result<IntegrityResult, String> {
    let job = state
        .db
        .get_job(&id)?
        .ok_or_else(|| format!("Job not found: {id}"))?;
    let filter_preset = if state.plugins.is_enabled("smart-filters").await {
        state
            .plugins
            .get_setting("smart-optimizer", "filter_preset")
            .await
            .unwrap_or_else(|| "dev_full".into())
    } else {
        "off".into()
    };
    state.daemon.verify_job_integrity(&job, &filter_preset).await
}

// ── Cloud Services & Long-Lasting Sessions ────────────────────────────────────

#[tauri::command]
pub async fn list_services(state: State<'_, AppState>) -> Result<Vec<ServiceRemote>, String> {
    state.sessions.list_services().await
}

#[tauri::command]
pub async fn create_service(
    state: State<'_, AppState>,
    input: CreateRemoteInput,
) -> Result<(), String> {
    if input.name.trim().is_empty() {
        return Err("Service name is required".into());
    }
    state
        .daemon
        .create_remote(&input.name, &input.provider_type, input.parameters)
        .await?;
    state
        .plugins
        .dispatch_hook(
            "on_remote_added",
            serde_json::json!({ "name": input.name, "type": input.provider_type }),
        )
        .await;
    let _ = state.sessions.check_remote(&input.name).await;
    Ok(())
}

#[tauri::command]
pub async fn delete_service(state: State<'_, AppState>, name: String) -> Result<(), String> {
    state.daemon.delete_remote(&name).await
}

#[tauri::command]
pub async fn rename_service(
    state: State<'_, AppState>,
    old_name: String,
    new_name: String,
) -> Result<(), String> {
    let old_clean = old_name.trim().to_string();
    let new_clean = new_name.trim().to_string();
    state.daemon.rename_remote(&old_clean, &new_clean).await?;
    let _ = state.db.rename_remote_in_jobs(&old_clean, &new_clean);
    state.sessions.rename_health(&old_clean, &new_clean).await;
    // Re-check renamed service so daemon & session status stay in sync
    let _ = state.sessions.check_remote(&new_clean).await;
    Ok(())
}

#[tauri::command]
pub async fn list_remote_entries(
    state: State<'_, AppState>,
    remote: String,
    path: String,
) -> Result<Vec<RemoteEntry>, String> {
    state.daemon.list_remote_entries(&remote, &path).await
}

#[tauri::command]
pub async fn download_from_remote(
    state: State<'_, AppState>,
    remote: String,
    remote_path: String,
    is_dir: bool,
    local_dest: String,
) -> Result<String, String> {
    let task_id = format!("dl-{remote}-{remote_path}");
    let leaf = remote_path
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(&remote);
    state
        .scheduler
        .emit_task_progress(TaskProgress {
            task_id: task_id.clone(),
            job_id: None,
            title: format!("Downloading from {remote}"),
            detail: format!("Downloading '{leaf}' to device..."),
            percent: None,
            active: true,
        })
        .await;
    let res = state
        .daemon
        .download_from_remote(&remote, &remote_path, is_dir, &local_dest)
        .await;
    state
        .scheduler
        .emit_task_progress(TaskProgress {
            task_id,
            job_id: None,
            title: String::new(),
            detail: String::new(),
            percent: None,
            active: false,
        })
        .await;
    res
}

#[tauri::command]
pub async fn check_service_session(
    state: State<'_, AppState>,
    name: String,
) -> Result<SessionHealth, String> {
    Ok(state.sessions.check_remote(&name).await)
}

#[tauri::command]
pub async fn refresh_all_sessions(state: State<'_, AppState>) -> Result<Vec<ServiceRemote>, String> {
    state.sessions.refresh_all_sessions().await;
    state.sessions.list_services().await
}

#[tauri::command]
pub async fn authorize_service_oauth(
    state: State<'_, AppState>,
    provider_type: String,
) -> Result<String, String> {
    state.daemon.authorize_oauth(&provider_type).await
}

#[tauri::command]
pub async fn authorize_service_pkce(
    state: State<'_, AppState>,
    mut input: PkceOAuthInput,
) -> Result<String, String> {
    if input
        .broker_url
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .is_empty()
    {
        if let Ok(settings) = state.db.get_settings() {
            if !settings.oauth_broker_url.trim().is_empty() {
                input.broker_url = Some(settings.oauth_broker_url);
            }
        }
    }

    match run_pkce_oauth(&input).await {
        Ok(token) => Ok(token),
        Err(e) if e == "NO_CLIENT_OR_BROKER" => {
            state.daemon.authorize_oauth(&input.provider_type).await
        }
        Err(e) => Err(e),
    }
}

#[tauri::command]
pub async fn create_crypt_vault(
    state: State<'_, AppState>,
    input: CreateCryptInput,
) -> Result<(), String> {
    if input.name.trim().is_empty() || input.password.len() < 6 {
        return Err("Vault name and a password of at least 6 characters are required".into());
    }
    state.daemon.create_crypt_vault(&input).await?;
    let _ = state.sessions.check_remote(&input.name).await;
    Ok(())
}

async fn require_device_sync_plugin(state: &State<'_, AppState>) -> Result<(), String> {
    if !state.plugins.is_enabled("device-sync-hub").await {
        return Err(
            "Multi-Device Sync & Nearby Pairing plugin is not enabled. Install and enable it in Settings → Plugins.".into(),
        );
    }
    Ok(())
}

#[tauri::command]
pub async fn export_pairing(
    state: State<'_, AppState>,
    pin: String,
    remotes: Option<Vec<String>>,
) -> Result<PairingExport, String> {
    require_device_sync_plugin(&state).await?;
    export_pairing_bundle(state.daemon.config_path(), &pin, remotes)
}

#[tauri::command]
pub async fn import_pairing(
    state: State<'_, AppState>,
    payload: String,
    pin: String,
) -> Result<usize, String> {
    require_device_sync_plugin(&state).await?;
    let count = import_pairing_bundle(state.daemon.config_path(), &payload, &pin)?;
    state.sessions.refresh_all_sessions().await;
    Ok(count)
}

#[tauri::command]
pub async fn start_nearby_share(
    state: State<'_, AppState>,
    pin: String,
    remotes: Option<Vec<String>>,
) -> Result<NearbyShareInfo, String> {
    require_device_sync_plugin(&state).await?;
    let discovery_mode = state
        .plugins
        .get_setting("device-sync-hub", "discovery_mode")
        .await
        .unwrap_or_else(|| "lan_and_qr".into());
    let broadcast_udp = discovery_mode == "lan_and_qr";
    let allow_file_receive = state
        .plugins
        .get_setting("device-sync-hub", "allow_file_receive")
        .await
        .map(|v| v != "false")
        .unwrap_or(true);
    let share_live_stats = state
        .plugins
        .get_setting("device-sync-hub", "share_live_stats")
        .await
        .map(|v| v != "false")
        .unwrap_or(true);

    let bundle = export_pairing_bundle(state.daemon.config_path(), &pin, remotes)?;
    let rclone_conf = std::fs::read_to_string(state.daemon.config_path()).unwrap_or_default();
    let settings = state.db.get_settings().unwrap_or_default();
    let plugins = state.plugins.reload().await.unwrap_or_default();
    let full_payload = FullConfigPayload {
        rclone_conf,
        settings,
        plugins,
    };
    let encrypted_full = encrypt_full_bundle(&full_payload, &pin)?;

    state
        .nearby
        .start_sharing(
            bundle.payload,
            encrypted_full,
            bundle.remote_count,
            broadcast_udp,
            allow_file_receive,
            share_live_stats,
            Arc::clone(&state.db),
            Arc::clone(&state.daemon),
            Arc::clone(&state.scheduler),
        )
        .await
}

#[tauri::command]
pub async fn stop_nearby_share(state: State<'_, AppState>) -> Result<(), String> {
    state.nearby.stop_sharing().await;
    Ok(())
}

#[tauri::command]
pub async fn discover_nearby_devices(
    state: State<'_, AppState>,
    timeout_ms: Option<u64>,
) -> Result<Vec<NearbyDevice>, String> {
    require_device_sync_plugin(&state).await?;
    let default_ms: u64 = state
        .plugins
        .get_setting("device-sync-hub", "discovery_timeout")
        .await
        .and_then(|v| v.parse().ok())
        .unwrap_or(3000);
    state
        .nearby
        .discover_devices(timeout_ms.unwrap_or(default_ms))
        .await
}

#[tauri::command]
pub async fn import_from_nearby_device(
    state: State<'_, AppState>,
    ip: String,
    port: u16,
    pin: String,
) -> Result<usize, String> {
    require_device_sync_plugin(&state).await?;
    let payload = state.nearby.fetch_bundle(&ip, port).await?;
    let count = import_pairing_bundle(state.daemon.config_path(), &payload, &pin)?;
    state.sessions.refresh_all_sessions().await;
    Ok(count)
}

#[tauri::command]
pub async fn sync_full_from_nearby_device(
    state: State<'_, AppState>,
    ip: String,
    port: u16,
    pin: String,
) -> Result<FullSyncResult, String> {
    require_device_sync_plugin(&state).await?;
    let full = state.nearby.fetch_full_bundle(&ip, port, &pin).await?;

    // 1. Merge rclone.conf services via temporary file so existing services are preserved
    let mut services_imported = 0usize;
    if !full.rclone_conf.trim().is_empty() {
        let tmp_conf = std::env::temp_dir().join(format!(
            "ab3_fullsync_{}.conf",
            uuid::Uuid::new_v4()
        ));
        if std::fs::write(&tmp_conf, &full.rclone_conf).is_ok() {
            services_imported = state
                .daemon
                .import_rclone_conf(&tmp_conf)
                .await
                .unwrap_or(0);
            let _ = std::fs::remove_file(&tmp_conf);
        }
    }

    // 2. Sync AppSettings (preserving local platform-specific autostart/metered defaults if needed)
    let settings_synced = state.db.save_settings(&full.settings).is_ok();
    let _ = state
        .daemon
        .set_bw_limit(&full.settings.global_bw_limit)
        .await;

    // 3. Import all plugins, plugin settings, and custom webhooks
    let plugins_imported = import_plugins_from_bundle(&state.plugins, &full.plugins).await;

    state.sessions.refresh_all_sessions().await;
    Ok(FullSyncResult {
        services_imported,
        plugins_imported,
        settings_synced,
    })
}

#[tauri::command]
pub async fn send_file_to_nearby_device(
    state: State<'_, AppState>,
    ip: String,
    port: u16,
    local_path: String,
) -> Result<String, String> {
    require_device_sync_plugin(&state).await?;
    let norm = normalize_local_path(&local_path);
    let p = PathBuf::from(&norm);
    let fname = p
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".into());
    let task_id = format!("lan-send-{ip}-{fname}");
    state
        .scheduler
        .emit_task_progress(TaskProgress {
            task_id: task_id.clone(),
            job_id: None,
            title: format!("Sending '{fname}' over Wi-Fi"),
            detail: format!("Transferring directly to {ip}..."),
            percent: None,
            active: true,
        })
        .await;
    let res = state.nearby.send_file_to_peer(&ip, port, &p).await;
    state
        .scheduler
        .emit_task_progress(TaskProgress {
            task_id,
            job_id: None,
            title: String::new(),
            detail: String::new(),
            percent: None,
            active: false,
        })
        .await;
    res
}

#[tauri::command]
pub async fn get_nearby_peer_stats(
    state: State<'_, AppState>,
    timeout_ms: Option<u64>,
) -> Result<Vec<PeerDeviceStats>, String> {
    if !state.plugins.is_enabled("device-sync-hub").await {
        return Ok(Vec::new());
    }
    let devices = state
        .nearby
        .discover_devices(timeout_ms.unwrap_or(2000))
        .await?;
    let mut stats_list = Vec::new();
    for dev in devices {
        if let Ok(st) = state.nearby.fetch_peer_stats(&dev.ip, dev.port).await {
            stats_list.push(st);
        }
    }
    Ok(stats_list)
}

#[tauri::command]
pub async fn update_device_power_state(
    state: State<'_, AppState>,
    metered: bool,
    battery_pct: Option<u8>,
    charging: bool,
) -> Result<(), String> {
    state
        .scheduler
        .update_power_state(DevicePowerState {
            metered,
            battery_pct,
            charging,
        })
        .await;
    Ok(())
}

#[tauri::command]
pub async fn sync_services_push(
    state: State<'_, AppState>,
    hub_remote: String,
    passphrase: String,
) -> Result<usize, String> {
    if passphrase.trim().len() < 6 {
        return Err("Sync passphrase must be at least 6 characters".into());
    }
    let bundle = export_pairing_bundle(state.daemon.config_path(), &passphrase, None)?;
    let tmp_file = state
        .daemon
        .config_path()
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join(".ab3_sync_push.tmp");
    std::fs::write(&tmp_file, &bundle.payload)
        .map_err(|e| format!("Failed to prepare encrypted sync file: {e}"))?;

    let remote_dst = format!(
        "{}:AutoBackupSync/services.ab3sync",
        hub_remote.trim().trim_end_matches(':')
    );
    let res = state
        .daemon
        .copy_single_file(&tmp_file.to_string_lossy(), &remote_dst)
        .await;
    let _ = std::fs::remove_file(&tmp_file);
    res?;
    Ok(bundle.remote_count)
}

#[tauri::command]
pub async fn sync_services_pull(
    state: State<'_, AppState>,
    hub_remote: String,
    passphrase: String,
) -> Result<usize, String> {
    if passphrase.trim().len() < 6 {
        return Err("Sync passphrase must be at least 6 characters".into());
    }
    let tmp_file = state
        .daemon
        .config_path()
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join(".ab3_sync_pull.tmp");
    let remote_src = format!(
        "{}:AutoBackupSync/services.ab3sync",
        hub_remote.trim().trim_end_matches(':')
    );
    let dl = state
        .daemon
        .copy_single_file(&remote_src, &tmp_file.to_string_lossy())
        .await;
    if let Err(e) = dl {
        let _ = std::fs::remove_file(&tmp_file);
        return Err(e);
    }
    let payload = std::fs::read_to_string(&tmp_file)
        .map_err(|e| format!("Failed to read downloaded sync file: {e}"))?;
    let _ = std::fs::remove_file(&tmp_file);

    let imported = import_pairing_bundle(state.daemon.config_path(), &payload, &passphrase)?;
    state.sessions.refresh_all_sessions().await;
    Ok(imported)
}

#[tauri::command]
pub async fn import_rclone_config(
    state: State<'_, AppState>,
    path: String,
) -> Result<usize, String> {
    let count = state.daemon.import_rclone_conf(&PathBuf::from(path)).await?;
    state.sessions.refresh_all_sessions().await;
    Ok(count)
}

// ── Analytics & History ───────────────────────────────────────────────────────

#[tauri::command]
pub async fn get_analytics(
    state: State<'_, AppState>,
    days: Option<u32>,
) -> Result<AnalyticsSummary, String> {
    state.db.get_analytics(days.unwrap_or(14))
}

#[tauri::command]
pub async fn list_runs(
    state: State<'_, AppState>,
    limit: Option<u32>,
) -> Result<Vec<TransferRun>, String> {
    state.db.list_runs(limit.unwrap_or(50))
}

// ── Settings ──────────────────────────────────────────────────────────────────

#[tauri::command]
pub async fn get_settings(state: State<'_, AppState>) -> Result<AppSettings, String> {
    state.db.get_settings()
}

#[tauri::command]
pub async fn save_settings(
    state: State<'_, AppState>,
    settings: AppSettings,
) -> Result<AppSettings, String> {
    state.db.save_settings(&settings)?;
    let _ = state.daemon.set_bw_limit(&settings.global_bw_limit).await;
    Ok(settings)
}

// ── Plugin Host ───────────────────────────────────────────────────────────────

#[tauri::command]
pub async fn list_plugins(state: State<'_, AppState>) -> Result<Vec<PluginManifest>, String> {
    state.plugins.reload().await
}

#[tauri::command]
pub async fn toggle_plugin(
    state: State<'_, AppState>,
    id: String,
    enabled: bool,
) -> Result<PluginManifest, String> {
    state.plugins.set_enabled(&id, enabled).await
}

#[tauri::command]
pub async fn update_plugin_settings(
    state: State<'_, AppState>,
    id: String,
    settings: std::collections::HashMap<String, String>,
) -> Result<PluginManifest, String> {
    state.plugins.update_settings(&id, settings).await
}

#[tauri::command]
pub async fn get_plugins_dir(state: State<'_, AppState>) -> Result<String, String> {
    Ok(state.plugins.plugins_dir().to_string_lossy().to_string())
}

#[tauri::command]
pub async fn create_webhook_plugin(
    state: State<'_, AppState>,
    name: String,
    webhook_url: String,
    hooks: Vec<String>,
) -> Result<PluginManifest, String> {
    state
        .plugins
        .create_webhook_plugin(&name, &webhook_url, hooks)
        .await
}

#[tauri::command]
pub async fn test_webhook_plugin(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.plugins.test_webhook(&id).await
}

#[tauri::command]
pub async fn delete_plugin(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.plugins.delete_plugin(&id).await
}

#[tauri::command]
pub async fn list_plugin_catalog(state: State<'_, AppState>) -> Result<Vec<CatalogPlugin>, String> {
    Ok(state.plugins.catalog().await)
}

#[tauri::command]
pub async fn install_catalog_plugin(
    state: State<'_, AppState>,
    id: String,
) -> Result<PluginManifest, String> {
    state.plugins.install_catalog_plugin(&id).await
}

#[tauri::command]
pub async fn install_plugin_from_url(
    state: State<'_, AppState>,
    url: String,
) -> Result<PluginManifest, String> {
    state.plugins.install_from_url(&url).await
}

#[tauri::command]
pub async fn install_plugin_from_file(
    state: State<'_, AppState>,
    path: String,
) -> Result<PluginManifest, String> {
    state.plugins.install_from_file(&PathBuf::from(path)).await
}

// ── Automatic GitHub Updater ──────────────────────────────────────────────────

#[tauri::command]
pub async fn check_for_updates(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<UpdateInfo, String> {
    state.updater.check_for_updates(Some(&app)).await
}

#[tauri::command]
pub async fn get_update_status(state: State<'_, AppState>) -> Result<UpdateProgress, String> {
    Ok(state.updater.status().await)
}

#[tauri::command]
pub async fn install_update_now(
    app: AppHandle,
    state: State<'_, AppState>,
    force: Option<bool>,
) -> Result<(), String> {
    let updater = Arc::clone(&state.updater);
    let daemon = Arc::clone(&state.daemon);
    let scheduler = Arc::clone(&state.scheduler);
    let force_flag = force.unwrap_or(false);
    tokio::spawn(async move {
        let _ = updater
            .download_and_install(app, daemon, scheduler, force_flag)
            .await;
    });
    Ok(())
}

/// Returns a safe, redacted diagnostic report (no passwords, tokens, or private paths)
/// for the in-app "Report a Problem" issue reporter.
#[tauri::command]
pub async fn get_diagnostics_bundle(state: State<'_, AppState>) -> Result<String, String> {
    let status = state.daemon.status().await;
    let plugins = state.plugins.list().await;
    let enabled_plugins: Vec<String> = plugins
        .into_iter()
        .filter(|p| p.enabled)
        .map(|p| format!("{}@{}", p.id, p.version))
        .collect();
    let recent_errors: Vec<String> = state
        .db
        .list_runs(15)
        .unwrap_or_default()
        .into_iter()
        .filter(|r| r.status == "failed" || r.status == "insufficient_space")
        .take(5)
        .map(|r| {
            format!(
                "- [{}] {} ({}): {}",
                r.started_at,
                r.mode,
                r.status,
                r.error_message.unwrap_or_else(|| "no details".into())
            )
        })
        .collect();

    Ok(format!(
        "### System Diagnostics\n\
         - **App Version**: v{}\n\
         - **Platform**: {} ({})\n\
         - **Rclone Version**: {}\n\
         - **Daemon Online**: {}\n\
         - **Daemon Restarts**: {}\n\
         - **Enabled Plugins**: {}\n\n\
         ### Recent Failed Runs\n{}",
        env!("CARGO_PKG_VERSION"),
        status.platform,
        std::env::consts::ARCH,
        status.rclone_version.unwrap_or_else(|| "unknown".into()),
        status.online,
        status.restart_count,
        if enabled_plugins.is_empty() {
            "none".into()
        } else {
            enabled_plugins.join(", ")
        },
        if recent_errors.is_empty() {
            "None recorded".into()
        } else {
            recent_errors.join("\n")
        }
    ))
}

#[tauri::command]
pub async fn open_external_url(url: String) -> Result<(), String> {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://") && !trimmed.starts_with("http://") {
        return Err("Only http:// or https:// URLs can be opened".into());
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        open::that(trimmed).map_err(|e| format!("Failed to open browser: {e}"))?;
        Ok(())
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        Err("OPEN_IN_WEBVIEW".into())
    }
}
