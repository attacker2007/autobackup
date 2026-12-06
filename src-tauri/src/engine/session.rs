use crate::engine::rcd::RcloneDaemon;
use crate::models::{ServiceRemote, SessionHealth};
use chrono::Utc;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;

/// Maintains long-lasting cloud sessions by proactively checking remote health
/// and triggering silent OAuth2 token refreshes before tokens expire.
pub struct SessionManager {
    daemon: Arc<RcloneDaemon>,
    health_map: RwLock<HashMap<String, SessionHealth>>,
}

impl SessionManager {
    pub fn new(daemon: Arc<RcloneDaemon>) -> Arc<Self> {
        Arc::new(Self {
            daemon,
            health_map: RwLock::new(HashMap::new()),
        })
    }

    pub async fn list_services(&self) -> Result<Vec<ServiceRemote>, String> {
        let remotes = self.daemon.list_remotes().await?;
        let map = self.health_map.read().await;
        Ok(remotes
            .into_iter()
            .map(|(name, provider_type)| {
                let health = map.get(&name).cloned().unwrap_or_default();
                ServiceRemote {
                    name,
                    provider_type,
                    health,
                }
            })
            .collect())
    }

    /// Probes a single remote; rclone automatically refreshes & persists OAuth2 tokens on access.
    pub async fn check_remote(&self, name: &str) -> SessionHealth {
        {
            let mut map = self.health_map.write().await;
            let entry = map.entry(name.to_string()).or_default();
            entry.status = "refreshing".into();
        }

        let now = Utc::now().to_rfc3339();
        let health = match self.daemon.about_remote(name).await {
            Ok((used_bytes, total_bytes)) => SessionHealth {
                status: "healthy".into(),
                last_checked: Some(now),
                message: None,
                used_bytes,
                total_bytes,
            },
            Err(about_err) => {
                // Some backends (S3, SFTP, WebDAV) don't implement `about`; fall back to lightweight list probe
                if about_err.contains("doesn't support about")
                    || about_err.contains("not implemented")
                    || about_err.contains("501")
                {
                    match self.daemon.probe_remote(name).await {
                        Ok(()) => SessionHealth {
                            status: "healthy".into(),
                            last_checked: Some(now),
                            message: None,
                            used_bytes: None,
                            total_bytes: None,
                        },
                        Err(e) => classify_error(now, &e),
                    }
                } else {
                    classify_error(now, &about_err)
                }
            }
        };

        let mut map = self.health_map.write().await;
        map.insert(name.to_string(), health.clone());
        health
    }

    /// Transfers cached health metadata when a service is renamed.
    pub async fn rename_health(&self, old_name: &str, new_name: &str) {
        let mut map = self.health_map.write().await;
        if let Some(health) = map.remove(old_name) {
            map.insert(new_name.to_string(), health);
        }
    }

    /// Proactive keep-alive pass across all configured remotes.
    pub async fn refresh_all_sessions(&self) {
        if let Ok(remotes) = self.daemon.list_remotes().await {
            for (name, _) in remotes {
                let _ = self.check_remote(&name).await;
                // Small stagger to keep CPU & API burst usage minimal
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            }
        }
    }
}

fn classify_error(now: String, err: &str) -> SessionHealth {
    let lower = err.to_lowercase();
    let status = if lower.contains("token")
        || lower.contains("unauthorized")
        || lower.contains("401")
        || lower.contains("403")
        || lower.contains("invalid_grant")
        || lower.contains("expired")
        || lower.contains("couldn't fetch")
        || (lower.contains("500") && (lower.contains("box") || lower.contains("oauth")))
    {
        "auth_required"
    } else if lower.contains("no such host")
        || lower.contains("network")
        || lower.contains("timeout")
        || lower.contains("connection refused")
    {
        "offline"
    } else {
        "auth_required"
    };

    SessionHealth {
        status: status.into(),
        last_checked: Some(now),
        message: Some(err.to_string()),
        used_bytes: None,
        total_bytes: None,
    }
}
