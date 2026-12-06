use crate::models::{CatalogPlugin, PluginManifest};
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::HashMap;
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
            .user_agent("AutoBackup-Webhook/3.0")
            .timeout(Duration::from_secs(12))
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
                        settings: HashMap::new(),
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
                "2.2.0",
                "Real-time LAN device linking with Direct IP fallback: sync services, settings, plugins & webhooks, transfer files between devices, and view live multi-device stats.",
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
                "2.1.0",
                "Streaming low-RAM ZIP archiver with Smart Store for media, configurable compression level (Fast / Balanced / Max), gentle multi-core CPU profile, and snapshot retention.",
                "Storage",
                &["on_job_start", "on_job_complete"],
            ),
            (
                "smart-optimizer",
                "Smart Filters & Off-Peak Optimizer",
                "2.1.0",
                "Skips OS junk and heavy dev caches (node_modules, .next, __pycache__, .venv, target/debug) and caps daytime bandwidth (09:00–18:00) for zero lag.",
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
                    settings: existing.map(|p| p.settings.clone()).unwrap_or_default(),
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
            settings: HashMap::new(),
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
                vec![
                    "on_job_complete".into(),
                    "on_job_error".into(),
                    "on_watchdog_alert".into(),
                ]
            } else {
                hooks
            },
            enabled: true,
            entry: None,
            webhook_url: Some(clean_url.to_string()),
            settings: HashMap::new(),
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

    pub async fn get_setting(&self, plugin_id: &str, key: &str) -> Option<String> {
        let guard = self.manifests.read().await;
        guard
            .iter()
            .find(|p| p.id == plugin_id && p.enabled)
            .and_then(|p| p.settings.get(key))
            .cloned()
    }

    pub async fn update_settings(
        &self,
        plugin_id: &str,
        settings: HashMap<String, String>,
    ) -> Result<PluginManifest, String> {
        let mut guard = self.manifests.write().await;
        let plugin = guard
            .iter_mut()
            .find(|p| p.id == plugin_id)
            .ok_or_else(|| format!("Plugin not found: {plugin_id}"))?;
        plugin.settings = settings;
        let updated = plugin.clone();
        drop(guard);

        self.save_manifest(&updated)?;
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
                    match client.post(&url).json(&body).send().await {
                        Ok(resp) if !resp.status().is_success() => {
                            let code = resp.status();
                            let txt = resp.text().await.unwrap_or_default();
                            tracing::warn!("Webhook delivery failed ({code}): {txt}");
                        }
                        Err(e) => {
                            tracing::warn!("Webhook network error: {e}");
                        }
                        _ => {}
                    }
                });
            }
        }
    }

    /// Sends a live test notification to a configured webhook plugin and returns an error
    /// if the endpoint rejects or fails to receive it.
    pub async fn test_webhook(&self, plugin_id: &str) -> Result<(), String> {
        let plugin = self
            .manifests
            .read()
            .await
            .iter()
            .find(|p| p.id == plugin_id)
            .cloned()
            .ok_or_else(|| format!("Webhook plugin not found: {plugin_id}"))?;
        let url = plugin
            .webhook_url
            .filter(|u| !u.trim().is_empty())
            .ok_or_else(|| "This plugin does not have a webhook URL configured".to_string())?;

        let sample = json!({
            "jobId": "test",
            "jobName": "Webhook Connection Test",
            "runId": "test0000",
            "status": "success",
            "mode": "SYNC",
            "destLabel": "AutoBackup/Test",
            "bytesTransferred": 1024 * 1024 * 12,
            "filesTransferred": 5,
            "avgSpeedBps": 6_400_000.0,
            "durationMs": 1900,
            "bwLimit": "Unlimited",
            "error": Value::Null
        });

        let body = format_webhook_body(&url, "on_job_complete", &sample);
        let resp = self
            .http
            .post(&url)
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("Failed to reach webhook URL: {e}"))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let detail = resp.text().await.unwrap_or_default();
            return Err(format!("Webhook returned HTTP {status}: {detail}"));
        }
        Ok(())
    }
}

fn detect_node_name() -> String {
    for key in ["COMPUTERNAME", "HOSTNAME", "USER"] {
        if let Ok(v) = std::env::var(key) {
            if !v.trim().is_empty() {
                return v.trim().to_string();
            }
        }
    }
    std::env::consts::OS.to_string()
}

fn format_bytes_short(bytes: u64) -> String {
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

fn format_webhook_body(url: &str, hook: &str, payload: &Value) -> Value {
    let node = detect_node_name();
    let job_name = payload
        .get("jobName")
        .and_then(|v| v.as_str())
        .unwrap_or("AutoBackup");
    let raw_status = payload
        .get("status")
        .and_then(|v| v.as_str())
        .unwrap_or(hook);
    let dest = payload
        .get("destLabel")
        .and_then(|v| v.as_str())
        .unwrap_or("Cloud");
    let mode = payload
        .get("mode")
        .and_then(|v| v.as_str())
        .unwrap_or("SYNC")
        .to_uppercase();
    let bytes = payload
        .get("bytesTransferred")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let speed = payload
        .get("avgSpeedBps")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    let bw_limit = payload
        .get("bwLimit")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Unlimited");
    let run_short: String = payload
        .get("runId")
        .and_then(|v| v.as_str())
        .unwrap_or("auto")
        .chars()
        .take(8)
        .collect();
    let err_msg = payload
        .get("error")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty());

    let (dot, badge, embed_title, color) = match raw_status {
        "success" => (
            "🟢",
            "SUCCESS",
            format!("✅ Backup Succeeded: {job_name}"),
            0x22c55eu32,
        ),
        "up_to_date" => (
            "🔵",
            "ALREADY SYNCED",
            format!("ℹ️ Already Synced: {job_name}"),
            0x3b82f6u32,
        ),
        "insufficient_space" => (
            "🔴",
            "LOW STORAGE",
            format!("❌ Storage Full: {job_name}"),
            0xef4444u32,
        ),
        _ => (
            "🔴",
            "FAILED",
            format!("❌ Backup Failed: {job_name}"),
            0xef4444u32,
        ),
    };

    let transfer_summary = if raw_status == "up_to_date" {
        "No changes".to_string()
    } else if speed > 0.0 {
        format!(
            "{} ({}/s)",
            format_bytes_short(bytes),
            format_bytes_short(speed as u64)
        )
    } else {
        format_bytes_short(bytes)
    };

    // Concise, phone & smartwatch-readable top-level notification line
    let content_line = match err_msg {
        Some(err) => {
            let short_err: String = err.chars().take(120).collect();
            format!(
                "{dot} **[{badge}]** `[{node}]` {job_name} → `{dest}` ({transfer_summary}) — {short_err}"
            )
        }
        None => format!(
            "{dot} **[{badge}]** `[{node}]` {job_name} → `{dest}` ({transfer_summary})"
        ),
    };

    if url.contains("discord.com/api/webhooks") || url.contains("discordapp.com/api/webhooks") {
        let mut fields = vec![
            json!({ "name": "Device Node", "value": format!("`{node}`"), "inline": true }),
            json!({ "name": "Status", "value": format!("`{badge}`"), "inline": true }),
            json!({ "name": "Transferred", "value": format!("`{transfer_summary}`"), "inline": true }),
            json!({ "name": "Destination Remote", "value": format!("`{dest}`"), "inline": true }),
            json!({ "name": "Mode", "value": format!("`{mode}`"), "inline": true }),
            json!({ "name": "Bandwidth Limit", "value": format!("`{bw_limit}`"), "inline": true }),
        ];
        if let Some(err) = err_msg {
            let trimmed_err: String = err.chars().take(500).collect();
            fields.push(json!({
                "name": "Error Details",
                "value": format!("```{trimmed_err}```"),
                "inline": false
            }));
        }

        json!({
            "username": format!("AutoBackup Hub ({node})"),
            "content": content_line,
            "embeds": [{
                "title": embed_title,
                "description": format!("Backup job execution summary on device **{node}** for target **{dest}**."),
                "color": color,
                "fields": fields,
                "footer": {
                    "text": format!("Node: {node} • Log ID: {run_short} • AutoBackup Engine")
                },
                "timestamp": chrono::Utc::now().to_rfc3339()
            }]
        })
    } else if url.contains("hooks.slack.com") {
        json!({ "text": content_line })
    } else {
        json!({
            "event": hook,
            "summary": content_line,
            "data": payload
        })
    }
}
