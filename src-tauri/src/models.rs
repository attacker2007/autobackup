use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TransferMode {
    Copy,
    Sync,
    Move,
}

impl TransferMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            TransferMode::Copy => "copy",
            TransferMode::Sync => "sync",
            TransferMode::Move => "move",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.to_lowercase().as_str() {
            "sync" => TransferMode::Sync,
            "move" => TransferMode::Move,
            _ => TransferMode::Copy,
        }
    }

    pub fn rcd_endpoint(&self) -> &'static str {
        match self {
            TransferMode::Copy => "sync/copy",
            TransferMode::Sync => "sync/sync",
            TransferMode::Move => "sync/move",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferJob {
    pub id: String,
    pub name: String,
    /// Empty string or "local" means local filesystem; otherwise rclone remote name (e.g. "gdrive")
    pub source_remote: String,
    pub source_path: String,
    /// Empty string or "local" means local filesystem; otherwise rclone remote name (e.g. "onedrive")
    pub dest_remote: String,
    pub dest_path: String,
    pub mode: TransferMode,
    /// Standard 5-field or 6-field cron expression, or empty string for manual-only
    pub schedule_cron: String,
    pub enabled: bool,
    pub transfers: u32,
    pub checkers: u32,
    pub bw_limit: String,
    /// Optional versioned backup directory (e.g. "_versions") to keep deleted/overwritten files safe
    pub backup_dir: String,
    #[serde(default)]
    pub zip_before_upload: bool,
    pub last_run_at: Option<String>,
    pub next_run_at: Option<String>,
    pub last_status: String,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub consecutive_failures: u32,
    pub created_at: String,
}

impl TransferJob {
    pub fn source_fs(&self) -> String {
        format_fs(&self.source_remote, &self.source_path)
    }

    pub fn dest_fs(&self) -> String {
        format_fs(&self.dest_remote, &self.dest_path)
    }
}

pub fn format_fs(remote: &str, path: &str) -> String {
    let r = remote.trim().trim_end_matches(':');
    let p = path.trim();
    if r.is_empty() || r.eq_ignore_ascii_case("local") {
        p.to_string()
    } else {
        format!("{}:{}", r, p.trim_start_matches('/'))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateJobInput {
    pub name: String,
    pub source_remote: String,
    pub source_path: String,
    pub dest_remote: String,
    pub dest_path: String,
    pub mode: TransferMode,
    pub schedule_cron: String,
    pub enabled: bool,
    pub transfers: Option<u32>,
    pub checkers: Option<u32>,
    pub bw_limit: Option<String>,
    pub backup_dir: Option<String>,
    #[serde(default)]
    pub zip_before_upload: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceRemote {
    pub name: String,
    pub provider_type: String,
    pub health: SessionHealth,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionHealth {
    pub status: String, // "healthy" | "refreshing" | "auth_required" | "offline" | "unknown"
    pub last_checked: Option<String>,
    pub message: Option<String>,
    pub used_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
}

impl Default for SessionHealth {
    fn default() -> Self {
        Self {
            status: "unknown".into(),
            last_checked: None,
            message: None,
            used_bytes: None,
            total_bytes: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateRemoteInput {
    pub name: String,
    pub provider_type: String,
    pub parameters: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferRun {
    pub id: String,
    pub job_id: String,
    pub job_name: String,
    pub mode: String,
    pub source_label: String,
    pub dest_label: String,
    pub status: String, // "running" | "success" | "failed" | "cancelled"
    pub bytes_transferred: u64,
    pub files_transferred: u64,
    pub avg_speed_bps: f64,
    pub peak_speed_bps: f64,
    pub duration_ms: u64,
    pub error_message: Option<String>,
    pub started_at: String,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ActiveTransferItem {
    pub name: String,
    pub size: u64,
    pub bytes: u64,
    pub percentage: f64,
    pub speed: f64,
    pub eta: Option<u64>,
    pub group: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LiveStats {
    pub daemon_online: bool,
    pub speed_bps: f64,
    pub bytes_transferred: u64,
    pub total_bytes: u64,
    pub transfers_done: u64,
    pub errors: u64,
    pub eta_seconds: Option<u64>,
    pub active_job_ids: Vec<String>,
    pub active_transfers: Vec<ActiveTransferItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyStat {
    pub date: String,
    pub bytes_transferred: u64,
    pub files_transferred: u64,
    pub runs_count: u64,
    pub success_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceStat {
    pub service: String,
    pub bytes_transferred: u64,
    pub runs_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalyticsSummary {
    pub total_bytes_all_time: u64,
    pub total_bytes_30d: u64,
    pub total_bytes_today: u64,
    pub total_files_all_time: u64,
    pub total_runs: u64,
    pub success_rate: f64,
    pub avg_speed_bps: f64,
    pub peak_speed_bps: f64,
    pub daily: Vec<DailyStat>,
    pub by_service: Vec<ServiceStat>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppSettings {
    pub theme: String,        // "system" | "light" | "dark"
    pub language: String,     // "en" | "ar" | "es"
    pub run_in_background: bool,
    pub autostart: bool,
    pub max_concurrent_jobs: u32,
    pub default_transfers: u32,
    pub default_checkers: u32,
    pub global_bw_limit: String,
    pub session_keepalive_mins: u32,
    pub notifications_enabled: bool,
    pub oauth_broker_url: String,
    pub pause_on_metered: bool,
    pub auto_update: bool,
    pub max_retries: u32,
    pub retry_delay_secs: u32,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: "system".into(),
            language: "en".into(),
            run_in_background: true,
            autostart: false,
            max_concurrent_jobs: 3,
            default_transfers: 8,
            default_checkers: 16,
            global_bw_limit: String::new(),
            session_keepalive_mins: 30,
            notifications_enabled: true,
            oauth_broker_url: String::new(),
            pause_on_metered: cfg!(target_os = "android"),
            auto_update: true,
            max_retries: 2,
            retry_delay_secs: 30,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub author: Option<String>,
    pub hooks: Vec<String>,
    pub enabled: bool,
    pub entry: Option<String>,
    #[serde(default)]
    pub webhook_url: Option<String>,
    #[serde(default)]
    pub settings: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DryRunResult {
    pub files_to_transfer: u64,
    pub bytes_to_transfer: u64,
    pub notices: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IntegrityResult {
    pub ok: bool,
    pub differences: u64,
    pub checked_files: u64,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingExport {
    pub payload: String,
    pub qr_svg: String,
    pub remote_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateCryptInput {
    pub name: String,
    pub base_remote: String,
    pub base_path: String,
    pub password: String,
    pub salt: Option<String>,
    pub filename_encryption: String, // "standard" | "obfuscate" | "off"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PkceOAuthInput {
    pub provider_type: String,
    pub client_id: Option<String>,
    pub client_secret: Option<String>,
    pub broker_url: Option<String>,
    /// Optional region/hostname (e.g. "eapi.pcloud.com" for pCloud EU vs "api.pcloud.com" for US)
    pub hostname: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogPlugin {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub category: String,
    pub hooks: Vec<String>,
    pub installed: bool,
    pub enabled: bool,
    #[serde(default)]
    pub settings: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub has_update: bool,
    pub current_version: String,
    pub latest_version: String,
    pub release_url: String,
    pub download_url: Option<String>,
    pub release_notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgress {
    pub stage: String, // "idle" | "checking" | "available" | "downloading" | "waiting_for_jobs" | "installing" | "restarting" | "up_to_date" | "error"
    pub current_version: String,
    pub latest_version: Option<String>,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub percent: f64,
    pub message: Option<String>,
    pub release_url: Option<String>,
    pub download_url: Option<String>,
    pub release_notes: Option<String>,
}

impl Default for UpdateProgress {
    fn default() -> Self {
        Self {
            stage: "idle".into(),
            current_version: env!("CARGO_PKG_VERSION").to_string(),
            latest_version: None,
            downloaded_bytes: 0,
            total_bytes: 0,
            percent: 0.0,
            message: None,
            release_url: None,
            download_url: None,
            release_notes: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DaemonStatus {
    pub online: bool,
    pub app_version: String,
    pub rclone_version: Option<String>,
    pub config_path: String,
    pub uptime_seconds: u64,
    pub restart_count: u32,
    pub platform: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalDirListing {
    pub current_path: String,
    pub parent_path: Option<String>,
    pub roots: Vec<LocalEntry>,
    pub entries: Vec<LocalEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub mod_time: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NearbyDevice {
    pub ip: String,
    pub port: u16,
    pub device_name: String,
    pub platform: String,
    pub remote_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NearbyShareInfo {
    pub device_name: String,
    pub platform: String,
    pub local_ip: String,
    pub port: u16,
    pub remote_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskProgress {
    pub task_id: String,
    pub job_id: Option<String>,
    pub title: String,
    pub detail: String,
    pub percent: Option<f64>,
    pub active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerDeviceStats {
    pub ip: String,
    pub port: u16,
    pub device_name: String,
    pub platform: String,
    pub app_version: String,
    pub daemon_online: bool,
    pub speed_bps: f64,
    pub active_jobs: usize,
    pub total_bytes_today: u64,
    pub total_bytes_30d: u64,
    pub total_runs: u64,
    pub success_rate: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FullSyncResult {
    pub services_imported: usize,
    pub plugins_imported: usize,
    pub settings_synced: bool,
}
