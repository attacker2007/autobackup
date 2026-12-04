use crate::models::{NearbyDevice, NearbyShareInfo};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::{watch, Mutex};

const DISCOVERY_PORT: u16 = 53318;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct NearbyBeacon {
    app: String,
    device: String,
    platform: String,
    port: u16,
    remote_count: usize,
}

struct ActiveShare {
    stop_tx: watch::Sender<bool>,
}

/// LocalSend-style LAN device discovery and encrypted pairing transfer over Wi-Fi/Ethernet.
/// Uses UDP broadcast beacons on port 53318 + ephemeral local HTTP endpoint serving the
/// PIN-encrypted `AB3:...` bundle so credentials remain end-to-end encrypted on shared networks.
pub struct NearbyManager {
    active: Mutex<Option<ActiveShare>>,
}

impl NearbyManager {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            active: Mutex::new(None),
        })
    }

    pub async fn start_sharing(
        &self,
        encrypted_payload: String,
        remote_count: usize,
    ) -> Result<NearbyShareInfo, String> {
        self.stop_sharing().await;

        let listener = TcpListener::bind("0.0.0.0:0")
            .await
            .map_err(|e| format!("Failed to open local sharing port: {e}"))?;
        let port = listener
            .local_addr()
            .map_err(|e| e.to_string())?
            .port();

        let device_name = detect_device_name();
        let platform = std::env::consts::OS.to_string();
        let beacon = NearbyBeacon {
            app: "autobackup-v3".into(),
            device: device_name.clone(),
            platform: platform.clone(),
            port,
            remote_count,
        };
        let beacon_bytes = serde_json::to_vec(&beacon).map_err(|e| e.to_string())?;

        let (stop_tx, stop_rx) = watch::channel(false);

        // 1. Minimal local HTTP responder serving the encrypted AB3:... bundle at GET /pair
        let mut http_stop = stop_rx.clone();
        let payload_arc = Arc::new(encrypted_payload);
        tokio::spawn(async move {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5 * 60);
            loop {
                tokio::select! {
                    _ = http_stop.changed() => break,
                    _ = tokio::time::sleep_until(deadline) => break,
                    accept_res = listener.accept() => {
                        if let Ok((mut stream, _)) = accept_res {
                            let body = Arc::clone(&payload_arc);
                            tokio::spawn(async move {
                                let mut buf = [0u8; 512];
                                let _ = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut buf)).await;
                                let resp = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                    body.len(),
                                    body
                                );
                                let _ = stream.write_all(resp.as_bytes()).await;
                                let _ = stream.shutdown().await;
                            });
                        }
                    }
                }
            }
        });

        // 2. UDP LAN broadcaster (every 1.2s for up to 5 minutes)
        let mut udp_stop = stop_rx;
        tokio::spawn(async move {
            let Ok(sock) = UdpSocket::bind("0.0.0.0:0").await else {
                return;
            };
            let _ = sock.set_broadcast(true);
            let target = format!("255.255.255.255:{DISCOVERY_PORT}");
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5 * 60);
            loop {
                let _ = sock.send_to(&beacon_bytes, &target).await;
                tokio::select! {
                    _ = udp_stop.changed() => break,
                    _ = tokio::time::sleep_until(deadline) => break,
                    _ = tokio::time::sleep(Duration::from_millis(1200)) => {}
                }
            }
        });

        let info = NearbyShareInfo {
            device_name,
            platform,
            port,
            remote_count,
        };
        let mut guard = self.active.lock().await;
        *guard = Some(ActiveShare { stop_tx });
        Ok(info)
    }

    pub async fn stop_sharing(&self) {
        let mut guard = self.active.lock().await;
        if let Some(active) = guard.take() {
            let _ = active.stop_tx.send(true);
        }
    }

    /// Scans the local Wi-Fi/LAN for nearby AutoBackup devices broadcasting on UDP 53318.
    pub async fn discover_devices(&self, timeout_ms: u64) -> Result<Vec<NearbyDevice>, String> {
        let bind_addr: SocketAddr = format!("0.0.0.0:{DISCOVERY_PORT}")
            .parse()
            .map_err(|e| format!("{e}"))?;
        let sock = UdpSocket::bind(bind_addr).await.map_err(|e| {
            format!("Could not listen for nearby devices on UDP {DISCOVERY_PORT}: {e}")
        })?;

        let mut found: HashMap<String, NearbyDevice> = HashMap::new();
        let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms.clamp(1000, 8000));
        let mut buf = [0u8; 2048];

        while tokio::time::Instant::now() < deadline {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            match tokio::time::timeout(remaining, sock.recv_from(&mut buf)).await {
                Ok(Ok((len, addr))) => {
                    if let Ok(beacon) = serde_json::from_slice::<NearbyBeacon>(&buf[..len]) {
                        if beacon.app == "autobackup-v3" {
                            let ip = addr.ip().to_string();
                            let key = format!("{ip}:{}", beacon.port);
                            found.insert(
                                key,
                                NearbyDevice {
                                    ip,
                                    port: beacon.port,
                                    device_name: beacon.device,
                                    platform: beacon.platform,
                                    remote_count: beacon.remote_count,
                                },
                            );
                        }
                    }
                }
                _ => break,
            }
        }

        let mut list: Vec<NearbyDevice> = found.into_values().collect();
        list.sort_by(|a, b| a.device_name.cmp(&b.device_name));
        Ok(list)
    }

    /// Fetches the encrypted `AB3:...` pairing bundle from a discovered nearby device.
    pub async fn fetch_bundle(&self, ip: &str, port: u16) -> Result<String, String> {
        let url = format!("http://{ip}:{port}/pair");
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(8))
            .build()
            .map_err(|e| e.to_string())?;
        let resp = client
            .get(&url)
            .send()
            .await
            .map_err(|e| format!("Could not reach nearby device ({ip}:{port}): {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("Nearby device returned HTTP {}", resp.status()));
        }
        let body = resp.text().await.map_err(|e| e.to_string())?;
        let trimmed = body.trim().to_string();
        if !trimmed.starts_with("AB3:") {
            return Err("Nearby device did not return a valid AutoBackup pairing bundle".into());
        }
        Ok(trimmed)
    }
}

fn detect_device_name() -> String {
    for key in ["COMPUTERNAME", "HOSTNAME", "USER"] {
        if let Ok(v) = std::env::var(key) {
            if !v.trim().is_empty() {
                return v.trim().to_string();
            }
        }
    }
    match std::env::consts::OS {
        "android" => "Android Device".into(),
        "macos" => "Mac".into(),
        "windows" => "Windows PC".into(),
        other => format!("AutoBackup ({other})"),
    }
}
