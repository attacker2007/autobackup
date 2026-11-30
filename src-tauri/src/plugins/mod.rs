use crate::models::PluginManifest;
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
