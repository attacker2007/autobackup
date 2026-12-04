use crate::models::{CatalogPlugin, PluginManifest};
use reqwest::Client;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::RwLock;

/// Lightweight plugin host that discovers plugin manifests in `<config_dir>/plugins/*/plugin.json`
/// and natively executes webhook-based notification plugins (Discord, Slack, ntfy.sh, custom HTTP)
/// with zero external runtime overhead.
pub struct PluginHost {
    plugins_dir: PathBuf,
    manifests: RwLock<Vec<PluginManifest>>,
    http: Client,
}

impl PluginHost {
    pub fn new(config_dir: &Path) -> Arc<Self> {
        let plugins_dir = config_dir.join("plugins");
        let _ = std::fs::create_dir_all(&plugins_dir);
        let http = Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .expect("Failed to build plugin HTTP client");
        Arc::new(Self {
            plugins_dir,
            manifests: RwLock::new(Vec::new()),
            http,
        })
    }

    pub fn plugins_dir(&self) -> &Path {
        &self.plugins_dir
    }

    pub async fn reload(&self) -> Result<Vec<PluginManifest>, String> {
        let mut found = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&self.plugins_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    let manifest_path = path.join("plugin.json");
                    if manifest_path.is_file() {
                        if let Ok(raw) = std::fs::read_to_string(&manifest_path) {
                            if let Ok(manifest) = serde_json::from_str::<PluginManifest>(&raw) {
                                found.push(manifest);
                            }
                        }
                    }
                }
            }
        }
        found.sort_by(|a, b| a.name.cmp(&b.name));
        let mut guard = self.manifests.write().await;
        *guard = found.clone();
        Ok(found)
    }

    pub async fn list(&self) -> Vec<PluginManifest> {
        self.manifests.read().await.clone()
    }

    pub async fn is_enabled(&self, plugin_id: &str) -> bool {
        self.manifests
            .read()
            .await
            .iter()
            .any(|p| p.id == plugin_id && p.enabled)
    }

    pub async fn catalog(&self) -> Vec<CatalogPlugin> {
        let installed = self.manifests.read().await;
        let defs: &[(&str, &str, &str, &str, &[&str])] = &[
            (
                "crypt-vault",
                "Zero-Knowledge Encrypted Vaults",
                "Encrypt files and filenames client-side using rclone crypt before uploading to any cloud.",
                "Security",
                &["on_remote_added"],
            ),
            (
                "dry-run-preview",
                "Dry-Run Change Preview",
                "Simulate any copy, sync, or move job before running it so you can see planned changes safely.",
                "Safety",
                &["on_job_start"],
            ),
            (
                "integrity-verifier",
                "Checksum Integrity Verifier",
                "Verify remote files against source checksums (rclone check) to detect missing or corrupted files.",
                "Safety",
                &["on_job_complete"],
            ),
            (
                "qr-device-pairing",
                "Encrypted QR Device Pairing",
                "Export connected services as a PIN-encrypted QR code to link Android & Desktop in seconds.",
                "Connectivity",
                &["on_remote_added"],
            ),
            (
                "cloud-config-sync",
                "Encrypted Multi-Device Config Sync",
                "Push and pull your encrypted services list across Windows, macOS, and Android using any cloud you already connected.",
                "Connectivity",
                &["on_remote_added"],
            ),
            (
                "cloud-explorer",
                "Cloud Explorer & Downloader",
                "Browse folders and backed-up files on any connected cloud service and download them straight to your device.",
                "Connectivity",
                &["on_remote_added"],
            ),
            (
                "webhook-alerts",
                "Webhook Alerts (Discord / Slack / ntfy)",
                "Send real-time HTTP notifications when background jobs complete or fail.",
                "Automation",
                &["on_job_complete", "on_job_error", "on_watchdog_alert"],
            ),
            (
                "post-sync-verify",
                "Auto Post-Sync Checksum Audit",
                "Automatically runs checksum verification after every completed sync or move job and alerts if files mismatch.",
                "Safety",
                &["on_job_complete", "on_job_error"],
            ),
            (
                "stale-job-watchdog",
                "Failure & Stale-Job Watchdog",
                "Detects consecutive job failures (2+ in a row) and escalates urgent desktop and webhook alerts.",
                "Reliability",
                &["on_job_error", "on_watchdog_alert"],
            ),
            (
                "smart-filters",
                "Smart Exclusion Filters",
                "Automatically skips OS junk, temp files, and build caches (node_modules, .DS_Store, Thumbs.db, *.tmp) to save bandwidth.",
                "Productivity",
                &["on_job_start"],
            ),
            (
                "bandwidth-scheduler",
                "Off-Peak Bandwidth Scheduler",
                "Caps background transfer speed to 10 MB/s during daytime work hours (09:00–18:00) and unlocks full speed overnight.",
                "Performance",
                &["on_job_start"],
            ),
            (
                "retention-pruner",
                "Versioned Snapshot Retention",
                "Automatically prunes old dated snapshot folders inside your versioned backup directory so cloud storage stays tidy.",
                "Storage",
                &["on_job_complete"],
            ),
        ];

        defs.iter()
            .map(|(id, name, desc, cat, hooks)| {
                let existing = installed.iter().find(|p| p.id == *id);
                CatalogPlugin {
                    id: (*id).into(),
                    name: (*name).into(),
                    version: "1.0.0".into(),
                    description: (*desc).into(),
                    category: (*cat).into(),
                    hooks: hooks.iter().map(|h| (*h).into()).collect(),
                    installed: existing.is_some(),
                    enabled: existing.map(|p| p.enabled).unwrap_or(false),
                }
            })
            .collect()
    }

    pub async fn install_catalog_plugin(&self, plugin_id: &str) -> Result<PluginManifest, String> {
        let cat = self.catalog().await;
        let item = cat
            .into_iter()
            .find(|c| c.id == plugin_id)
            .ok_or_else(|| format!("Unknown catalog plugin: {plugin_id}"))?;

        let manifest = PluginManifest {
            id: item.id.clone(),
            name: item.name,
            version: item.version,
            description: item.description,
            author: Some("AutoBackup Official".into()),
            hooks: item.hooks,
            enabled: true,
            entry: None,
            webhook_url: None,
        };
        self.save_manifest(&manifest)?;
        self.reload().await?;
        Ok(manifest)
    }

    pub async fn install_from_url(&self, url: &str) -> Result<PluginManifest, String> {
        let clean = url.trim();
        if !clean.starts_with("https://") && !clean.starts_with("http://") {
            return Err("Plugin URL must start with https:// or http://".into());
        }
        let resp = self
            .http
            .get(clean)
            .send()
            .await
            .map_err(|e| format!("Could not download plugin manifest: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("Plugin URL returned HTTP {}", resp.status()));
        }
        let manifest: PluginManifest = resp
            .json()
            .await
            .map_err(|e| format!("Invalid plugin.json format: {e}"))?;
        if manifest.id.trim().is_empty() || manifest.name.trim().is_empty() {
            return Err("Plugin manifest is missing required 'id' or 'name' fields".into());
        }
        self.save_manifest(&manifest)?;
        self.reload().await?;
        Ok(manifest)
    }

    pub async fn install_from_file(&self, path: &Path) -> Result<PluginManifest, String> {
        let raw = std::fs::read_to_string(path)
            .map_err(|e| format!("Could not read plugin file: {e}"))?;
        let manifest: PluginManifest =
            serde_json::from_str(&raw).map_err(|e| format!("Invalid plugin JSON: {e}"))?;
        if manifest.id.trim().is_empty() || manifest.name.trim().is_empty() {
            return Err("Plugin manifest is missing required 'id' or 'name' fields".into());
        }
        self.save_manifest(&manifest)?;
        self.reload().await?;
        Ok(manifest)
    }

    fn save_manifest(&self, manifest: &PluginManifest) -> Result<(), String> {
        let dir = self.plugins_dir.join(&manifest.id);
        std::fs::create_dir_all(&dir).map_err(|e| format!("Failed to create plugin dir: {e}"))?;
        let json = serde_json::to_string_pretty(manifest).map_err(|e| e.to_string())?;
        std::fs::write(dir.join("plugin.json"), json)
            .map_err(|e| format!("Failed to save plugin manifest: {e}"))
    }

    pub async fn create_webhook_plugin(
        &self,
        name: &str,
        webhook_url: &str,
        hooks: Vec<String>,
    ) -> Result<PluginManifest, String> {
        let clean_name = name.trim();
        let clean_url = webhook_url.trim();
        if clean_name.is_empty() || clean_url.is_empty() {
            return Err("Plugin name and webhook URL are required".into());
        }
        let slug: String = clean_name
            .to_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        let id = format!("webhook-{}", slug.trim_matches('-'));

        let manifest = PluginManifest {
            id: id.clone(),
            name: clean_name.to_string(),
            version: "1.0.0".to_string(),
            description: format!("Webhook alerts -> {clean_url}"),
            author: Some("AutoBackup".to_string()),
            hooks: if hooks.is_empty() {
                vec!["on_job_complete".into(), "on_job_error".into()]
            } else {
                hooks
            },
            enabled: true,
            entry: None,
            webhook_url: Some(clean_url.to_string()),
        };

        let dir = self.plugins_dir.join(&id);
        std::fs::create_dir_all(&dir).map_err(|e| format!("Failed to create plugin dir: {e}"))?;
        let json = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
        std::fs::write(dir.join("plugin.json"), json)
            .map_err(|e| format!("Failed to save plugin manifest: {e}"))?;

        self.reload().await?;
        Ok(manifest)
    }

    pub async fn delete_plugin(&self, plugin_id: &str) -> Result<(), String> {
        let dir = self.plugins_dir.join(plugin_id);
        if dir.is_dir() {
            std::fs::remove_dir_all(&dir)
                .map_err(|e| format!("Failed to remove plugin: {e}"))?;
        }
        self.reload().await?;
        Ok(())
    }

    pub async fn set_enabled(&self, plugin_id: &str, enabled: bool) -> Result<PluginManifest, String> {
        let mut guard = self.manifests.write().await;
        let plugin = guard
            .iter_mut()
            .find(|p| p.id == plugin_id)
            .ok_or_else(|| format!("Plugin not found: {plugin_id}"))?;
        plugin.enabled = enabled;
        let updated = plugin.clone();

        let manifest_path = self.plugins_dir.join(plugin_id).join("plugin.json");
        if manifest_path.is_file() {
            if let Ok(json) = serde_json::to_string_pretty(&updated) {
                let _ = std::fs::write(&manifest_path, json);
            }
        }
        Ok(updated)
    }

    /// Dispatches a lifecycle hook payload to enabled plugins that subscribe to `hook_name`.
    pub async fn dispatch_hook(&self, hook_name: &str, payload: Value) {
        let targets: Vec<PluginManifest> = {
            let plugins = self.manifests.read().await;
            plugins
                .iter()
                .filter(|p| p.enabled && p.hooks.iter().any(|h| h == hook_name))
                .cloned()
                .collect()
        };

        for plugin in targets {
            if let Some(url) = plugin.webhook_url.clone() {
                let client = self.http.clone();
                let hook = hook_name.to_string();
                let body = format_webhook_body(&url, &hook, &payload);
                tokio::spawn(async move {
                    let _ = client.post(&url).json(&body).send().await;
                });
            }
        }
    }
}

fn format_webhook_body(url: &str, hook: &str, payload: &Value) -> Value {
    let job_name = payload
        .get("jobName")
        .and_then(|v| v.as_str())
        .unwrap_or("AutoBackup");
    let status = payload
        .get("status")
        .and_then(|v| v.as_str())
        .unwrap_or(hook);
    let summary = format!("[AutoBackup] {job_name}: {status}");

    if url.contains("discord.com/api/webhooks") || url.contains("discordapp.com/api/webhooks") {
        json!({ "content": summary })
    } else if url.contains("hooks.slack.com") {
        json!({ "text": summary })
    } else {
        json!({
            "event": hook,
            "summary": summary,
            "data": payload
        })
    }
}
