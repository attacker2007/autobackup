use crate::db::Database;
use crate::engine::rcd::RcloneDaemon;
use crate::engine::session::SessionManager;
use crate::models::{
    AnalyticsSummary, AppSettings, CreateJobInput, CreateRemoteInput, DaemonStatus, LiveStats,
    PluginManifest, ServiceRemote, SessionHealth, TransferJob, TransferRun,
};
use crate::plugins::PluginHost;
use crate::scheduler::{compute_next_run, JobScheduler};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::State;

pub struct AppState {
    pub db: Arc<Database>,
    pub daemon: Arc<RcloneDaemon>,
    pub sessions: Arc<SessionManager>,
    pub scheduler: Arc<JobScheduler>,
    pub plugins: Arc<PluginHost>,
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
    state.db.list_jobs()
}

#[tauri::command]
pub async fn create_job(
    state: State<'_, AppState>,
    input: CreateJobInput,
) -> Result<TransferJob, String> {
    if input.name.trim().is_empty() {
        return Err("Job name is required".into());
    }
    if input.source_path.trim().is_empty() && input.source_remote.eq_ignore_ascii_case("local") {
        return Err("Source path is required for local endpoints".into());
    }
    let next_run = if input.enabled {
        compute_next_run(&input.schedule_cron)
    } else {
        None
    };
    state.db.create_job(input, next_run)
}

#[tauri::command]
pub async fn update_job(
    state: State<'_, AppState>,
    id: String,
    input: CreateJobInput,
) -> Result<TransferJob, String> {
    let next_run = if input.enabled {
        compute_next_run(&input.schedule_cron)
    } else {
        None
    };
    state.db.update_job(&id, input, next_run)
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
pub async fn get_plugins_dir(state: State<'_, AppState>) -> Result<String, String> {
    Ok(state.plugins.plugins_dir().to_string_lossy().to_string())
}
