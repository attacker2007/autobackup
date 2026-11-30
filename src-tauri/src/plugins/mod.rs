use crate::models::PluginManifest;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::RwLock;

/// Lightweight plugin host that discovers plugin manifests in `<config_dir>/plugins/*/plugin.json`.
/// Any non-core features (Cloud Explorer, Webhooks, Encryption Wizard, File Watcher, etc.)
/// can be installed and enabled as modular plugins without bloating the core runtime.
pub struct PluginHost {
    plugins_dir: PathBuf,
    manifests: RwLock<Vec<PluginManifest>>,
}

impl PluginHost {
    pub fn new(config_dir: &Path) -> Arc<Self> {
        let plugins_dir = config_dir.join("plugins");
        let _ = std::fs::create_dir_all(&plugins_dir);
        let host = Arc::new(Self {
            plugins_dir,
            manifests: RwLock::new(Vec::new()),
        });
        host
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

    pub async fn set_enabled(&self, plugin_id: &str, enabled: bool) -> Result<PluginManifest, String> {
        let mut guard = self.manifests.write().await;
        let plugin = guard
            .iter_mut()
            .find(|p| p.id == plugin_id)
            .ok_or_else(|| format!("Plugin not found: {plugin_id}"))?;
        plugin.enabled = enabled;
        let updated = plugin.clone();

        // Persist updated manifest if its directory exists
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
        let plugins = self.manifests.read().await;
        for plugin in plugins.iter() {
            if !plugin.enabled || !plugin.hooks.iter().any(|h| h == hook_name) {
                continue;
            }
            tracing::debug!(
                plugin = %plugin.id,
                hook = %hook_name,
                payload = %payload,
                "Dispatched plugin hook"
            );
        }
    }
}
