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
        // Automatically migrate obsolete legacy official plugins into their consolidated v2 suites
        self.migrate_legacy_plugins();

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

    /// Migrates obsolete pre-v3.0.6 official plugin folders into their merged v2 suite
    /// while leaving custom user webhook plugins untouched.
    fn migrate_legacy_plugins(&self) {
        let legacy_map: &[(&str, &str)] = &[
            ("dry-run-preview", "transfer-safety-suite"),
            ("integrity-verifier", "transfer-safety-suite"),
            ("post-sync-verify", "transfer-safety-suite"),
            ("qr-device-pairing", "device-sync-hub"),
            ("cloud-config-sync", "device-sync-hub"),
            ("webhook-alerts", "alerts-watchdog"),
            ("stale-job-watchdog", "alerts-watchdog"),
            ("smart-filters", "smart-optimizer"),
            ("bandwidth-scheduler", "smart-optimizer"),
            ("retention-pruner", "storage-saver"),
            ("max-compression", "storage-saver"),
        ];

        let catalog_defs = Self::catalog_defs();

        for (legacy_id, suite_id) in legacy_map {
            let legacy_dir = self.plugins_dir.join(legacy_id);
            let legacy_manifest_path = legacy_dir.join("plugin.json");
            if !legacy_manifest_path.is_file() {
                continue;
            }
            let Ok(raw) = std::fs::read_to_string(&legacy_manifest_path) else {
                continue;
            };
            let Ok(legacy) = serde_json::from_str::<PluginManifest>(&raw) else {
                continue;
            };
            // Never remove custom user webhook plugins
            if legacy.webhook_url.as_deref().map(|s| !s.trim().is_empty()).unwrap_or(false) {
                continue;
            }

            let suite_manifest_path = self.plugins_dir.join(suite_id).join("plugin.json");
            if !suite_manifest_path.is_file() {
                if let Some((id, name, version, desc, _cat, hooks)) =
                    catalog_defs.iter().find(|d| d.0 == *suite_id)
                {
                    let migrated = PluginManifest {
                        id: (*id).into(),
                        name: (*name).into(),
                        version: (*version).into(),
                        description: (*desc).into(),
                        author: Some("AutoBackup Official".into()),
                        hooks: hooks.iter().map(|h| (*h).into()).collect(),
                        enabled: legacy.enabled,
                        entry: None,
                        webhook_url: None,
                    };
                    let _ = self.save_manifest(&migrated);
                }
            }
            let _ = std::fs::remove_dir_all(&legacy_dir);
        }
    }

    fn catalog_defs() -> &'static [(&'static str, &'static str, &'static str, &'static str, &'static str, &'static [&'static str])] {
        &[
            (
                "transfer-safety-suite",
                "Safety & Verification Suite",
                "2.0.0",
                "All-in-one protection: Dry-Run change preview, manual checksum verification, and automatic post-sync integrity audits.",
                "Safety",
                &["on_job_start", "on_job_complete", "on_job_error"],
            ),
            (
                "device-sync-hub",
                "Multi-Device Sync & Nearby Pairing",
                "2.0.0",
                "Pair Desktop & Android via camera QR scanning, LocalSend-style nearby LAN auto-discovery, or encrypted cloud config sync.",
                "Connectivity",
                &["on_remote_added"],
            ),
            (
                "cloud-explorer",
                "Cloud Explorer & Downloader",
                "1.1.0",
                "Browse folders and backed-up files on any connected cloud service and download them straight to your device.",
                "Connectivity",
                &["on_remote_added"],
            ),
            (
                "storage-saver",
                "Ultra-Compact Archiver & Retention",
                "2.0.0",
                "Compresses local folders to minimum size (maximum Deflate level-9 compression) to save cloud storage, plus versioned snapshot retention.",
                "Storage",
                &["on_job_start", "on_job_complete"],
            ),
            (
                "smart-optimizer",
                "Smart Filters & Off-Peak Optimizer",
                "2.0.0",
                "Skips OS junk and build caches (node_modules, .DS_Store, Thumbs.db, *.tmp) and caps daytime bandwidth (09:00–18:00) for zero lag.",
                "Performance",
                &["on_job_start"],
            ),
            (
                "alerts-watchdog",
                "Alerts & Failure Watchdog",
                "2.0.0",
                "Real-time Discord, Slack, ntfy, or custom HTTP webhooks plus automatic escalation when a job fails 2+ times in a row.",
                "Automation",
                &["on_job_complete", "on_job_error", "on_watchdog_alert"],
            ),
            (
                "crypt-vault",
                "Zero-Knowledge Encrypted Vaults",
                "1.0.0",
                "Encrypt files and filenames client-side using rclone crypt before uploading to any cloud.",
                "Security",
                &["on_remote_added"],
            ),
        ]
    }

    pub async fn list(&self) -> Vec<PluginManifest> {
        self.manifests.read().await.clone()
    }

    pub async fn is_enabled(&self, plugin_id: &str) -> bool {
        let manifests = self.manifests.read().await;
        let has = |id: &str| manifests.iter().any(|p| p.id == id && p.enabled);
        if has(plugin_id) {
            return true;
        }
        // Backward-compatible mapping from legacy plugin IDs to consolidated v2 suites
        match plugin_id {
            "dry-run-preview" | "integrity-verifier" | "post-sync-verify" => {
                has("transfer-safety-suite")
            }
            "qr-device-pairing" | "cloud-config-sync" => has("device-sync-hub"),
            "webhook-alerts" | "stale-job-watchdog" => has("alerts-watchdog"),
            "smart-filters" | "bandwidth-scheduler" => has("smart-optimizer"),
            "retention-pruner" | "max-compression" => has("storage-saver"),
            _ => false,
        }
    }

    pub async fn catalog(&self) -> Vec<CatalogPlugin> {
        let installed = self.manifests.read().await;
        Self::catalog_defs()
            .iter()
            .map(|(id, name, version, desc, cat, hooks)| {
                let existing = installed.iter().find(|p| p.id == *id);
                CatalogPlugin {
                    id: (*id).into(),
                    name: (*name).into(),
                    version: (*version).into(),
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
