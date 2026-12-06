use crate::db::Database;
use crate::engine::rcd::RcloneDaemon;
use crate::models::{
    AppSettings, NearbyDevice, NearbyShareInfo, PeerDeviceStats, PluginManifest,
};
use crate::plugins::PluginHost;
use crate::scheduler::JobScheduler;
use base64::Engine as _;
use chacha20poly1305::{
    aead::{Aead, KeyInit},
    ChaCha20Poly1305, Nonce,
};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FullConfigPayload {
    pub rclone_conf: String,
    pub settings: AppSettings,
    pub plugins: Vec<PluginManifest>,
}

struct ActiveShare {
    stop_tx: watch::Sender<bool>,
}

/// LocalSend-style real-time LAN mesh for AutoBackup devices:
/// - UDP broadcast discovery on port 53318
/// - PIN-encrypted full config sync (services + settings + plugins + webhooks)
/// - Live multi-device statistics exchange (`GET /stats`)
/// - Direct device-to-device LAN file transfer (`POST /receive-file`)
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
        encrypted_pair_payload: String,
        encrypted_full_payload: String,
        remote_count: usize,
        broadcast_udp: bool,
        allow_file_receive: bool,
        share_live_stats: bool,
        db: Arc<Database>,
        daemon: Arc<RcloneDaemon>,
        scheduler: Arc<JobScheduler>,
    ) -> Result<NearbyShareInfo, String> {
        self.stop_sharing().await;

        let listener = TcpListener::bind("0.0.0.0:0")
            .await
            .map_err(|e| format!("Failed to open local sharing port: {e}"))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();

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

        // 1. Local HTTP server handling /pair, /full-bundle, /stats, and /receive-file
        let mut http_stop = stop_rx.clone();
        let pair_arc = Arc::new(encrypted_pair_payload);
        let full_arc = Arc::new(encrypted_full_payload);
        let dev_name_arc = Arc::new(device_name.clone());
        let plat_arc = Arc::new(platform.clone());

        tokio::spawn(async move {
            // Stay active for 30 minutes (or until user stops broadcasting) for real-time linked stats & transfers
            let deadline = tokio::time::Instant::now() + Duration::from_secs(30 * 60);
            loop {
                tokio::select! {
                    _ = http_stop.changed() => break,
                    _ = tokio::time::sleep_until(deadline) => break,
                    accept_res = listener.accept() => {
                        if let Ok((stream, _)) = accept_res {
                            let pair = Arc::clone(&pair_arc);
                            let full = Arc::clone(&full_arc);
                            let db_c = Arc::clone(&db);
                            let daemon_c = Arc::clone(&daemon);
                            let sched_c = Arc::clone(&scheduler);
                            let dev_c = Arc::clone(&dev_name_arc);
                            let plat_c = Arc::clone(&plat_arc);
                            tokio::spawn(async move {
                                handle_peer_http(
                                    stream,
                                    port,
                                    pair,
                                    full,
                                    allow_file_receive,
                                    share_live_stats,
                                    db_c,
                                    daemon_c,
                                    sched_c,
                                    dev_c,
                                    plat_c,
                                )
                                .await;
                            });
                        }
                    }
                }
            }
        });

        // 2. UDP LAN broadcaster (when discovery_mode allows LAN broadcast)
        let mut udp_stop = stop_rx;
        if broadcast_udp {
            tokio::spawn(async move {
                let Ok(sock) = UdpSocket::bind("0.0.0.0:0").await else {
                    return;
                };
                let _ = sock.set_broadcast(true);
                let target = format!("255.255.255.255:{DISCOVERY_PORT}");
                let deadline = tokio::time::Instant::now() + Duration::from_secs(30 * 60);
                loop {
                    let _ = sock.send_to(&beacon_bytes, &target).await;
                    tokio::select! {
                        _ = udp_stop.changed() => break,
                        _ = tokio::time::sleep_until(deadline) => break,
                        _ = tokio::time::sleep(Duration::from_millis(1500)) => {}
                    }
                }
            });
        }

        let info = NearbyShareInfo {
            device_name,
            platform,
            local_ip: detect_local_ip(),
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
        let deadline =
            tokio::time::Instant::now() + Duration::from_millis(timeout_ms.clamp(1000, 6000));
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

    /// Fetches the encrypted `AB3:...` services bundle from a discovered nearby device.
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

    /// Fetches and decrypts the full config bundle (services + settings + plugins + webhooks).
    pub async fn fetch_full_bundle(
        &self,
        ip: &str,
        port: u16,
        pin: &str,
    ) -> Result<FullConfigPayload, String> {
        let url = format!("http://{ip}:{port}/full-bundle");
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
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
        let encrypted = resp.text().await.map_err(|e| e.to_string())?;
        decrypt_full_bundle(encrypted.trim(), pin)
    }

    /// Fetches live statistics from a discovered nearby AutoBackup device.
    pub async fn fetch_peer_stats(&self, ip: &str, port: u16) -> Result<PeerDeviceStats, String> {
        let url = format!("http://{ip}:{port}/stats");
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(4))
            .build()
            .map_err(|e| e.to_string())?;
        let resp = client
            .get(&url)
            .send()
            .await
            .map_err(|e| format!("Could not fetch peer stats: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("Peer stats returned HTTP {}", resp.status()));
        }
        let mut stats: PeerDeviceStats = resp.json().await.map_err(|e| e.to_string())?;
        stats.ip = ip.to_string();
        stats.port = port;
        Ok(stats)
    }

    /// Sends a local file directly over LAN to a connected nearby AutoBackup device.
    pub async fn send_file_to_peer(
        &self,
        ip: &str,
        port: u16,
        local_path: &Path,
    ) -> Result<String, String> {
        if !local_path.is_file() {
            return Err(format!(
                "Selected file does not exist: {}",
                local_path.display()
            ));
        }
        let filename = local_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "transfer.bin".into());
        let data = tokio::fs::read(local_path)
            .await
            .map_err(|e| format!("Failed reading file: {e}"))?;

        let url = format!("http://{ip}:{port}/receive-file");
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(300))
            .build()
            .map_err(|e| e.to_string())?;
        let resp = client
            .post(&url)
            .header("X-Filename", &filename)
            .body(data)
            .send()
            .await
            .map_err(|e| format!("Failed sending file to nearby device: {e}"))?;
        if !resp.status().is_success() {
            let txt = resp.text().await.unwrap_or_default();
            return Err(format!("Peer rejected file transfer: {txt}"));
        }
        let saved_msg = resp.text().await.unwrap_or_else(|_| filename);
        Ok(saved_msg)
    }
}

async fn handle_peer_http(
    mut stream: tokio::net::TcpStream,
    port: u16,
    pair: Arc<String>,
    full: Arc<String>,
    allow_file_receive: bool,
    share_live_stats: bool,
    db: Arc<Database>,
    daemon: Arc<RcloneDaemon>,
    scheduler: Arc<JobScheduler>,
    device_name: Arc<String>,
    platform: Arc<String>,
) {
    // Read HTTP headers (up to 8 KB)
    let mut raw = Vec::with_capacity(4096);
    let mut tmp = [0u8; 2048];
    let header_end = loop {
        match tokio::time::timeout(Duration::from_secs(5), stream.read(&mut tmp)).await {
            Ok(Ok(0)) | Err(_) => return,
            Ok(Ok(n)) => {
                raw.extend_from_slice(&tmp[..n]);
                if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                    break pos + 4;
                }
                if raw.len() > 16384 {
                    return;
                }
            }
            Ok(Err(_)) => return,
        }
    };

    let header_text = String::from_utf8_lossy(&raw[..header_end]);
    let first_line = header_text.lines().next().unwrap_or("");
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("GET");
    let path = parts.next().unwrap_or("/");

    if method == "GET" && path == "/pair" {
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            pair.len(),
            pair
        );
        let _ = stream.write_all(resp.as_bytes()).await;
    } else if method == "GET" && path == "/full-bundle" {
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            full.len(),
            full
        );
        let _ = stream.write_all(resp.as_bytes()).await;
    } else if method == "GET" && path == "/stats" {
        if !share_live_stats {
            let _ = stream
                .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await;
            let _ = stream.shutdown().await;
            return;
        }
        let active_ids = scheduler.active_job_ids().await;
        let live = daemon.live_stats(active_ids.clone()).await;
        let analytics = db.get_analytics(30).ok();
        let stats = PeerDeviceStats {
            ip: String::new(),
            port,
            device_name: (*device_name).clone(),
            platform: (*platform).clone(),
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            daemon_online: live.daemon_online,
            speed_bps: live.speed_bps,
            active_jobs: active_ids.len(),
            total_bytes_today: analytics.as_ref().map(|a| a.total_bytes_today).unwrap_or(0),
            total_bytes_30d: analytics.as_ref().map(|a| a.total_bytes_30d).unwrap_or(0),
            total_runs: analytics.as_ref().map(|a| a.total_runs).unwrap_or(0),
            success_rate: analytics.as_ref().map(|a| a.success_rate).unwrap_or(100.0),
        };
        let body = serde_json::to_string(&stats).unwrap_or_else(|_| "{}".into());
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = stream.write_all(resp.as_bytes()).await;
    } else if method == "POST" && path == "/receive-file" {
        if !allow_file_receive {
            let msg = "File receiving is disabled in this device's Multi-Device Sync plugin options";
            let resp = format!(
                "HTTP/1.1 403 Forbidden\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                msg.len(),
                msg
            );
            let _ = stream.write_all(resp.as_bytes()).await;
            let _ = stream.shutdown().await;
            return;
        }
        let mut content_len: usize = 0;
        let mut filename = "received_file.bin".to_string();
        for line in header_text.lines().skip(1) {
            if let Some((k, v)) = line.split_once(':') {
                let kl = k.trim().to_ascii_lowercase();
                if kl == "content-length" {
                    content_len = v.trim().parse().unwrap_or(0);
                } else if kl == "x-filename" {
                    let clean: String = v
                        .trim()
                        .chars()
                        .filter(|c| !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
                        .collect();
                    if !clean.is_empty() {
                        filename = clean;
                    }
                }
            }
        }

        let recv_dir = default_receive_dir();
        let _ = std::fs::create_dir_all(&recv_dir);
        let dest_path = recv_dir.join(&filename);
        let mut file = match tokio::fs::File::create(&dest_path).await {
            Ok(f) => f,
            Err(e) => {
                let msg = format!("Cannot save file: {e}");
                let resp = format!(
                    "HTTP/1.1 500 Internal Server Error\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    msg.len(),
                    msg
                );
                let _ = stream.write_all(resp.as_bytes()).await;
                return;
            }
        };

        let initial_body = &raw[header_end..];
        let mut written = initial_body.len();
        let _ = file.write_all(initial_body).await;

        let mut buf = [0u8; 32 * 1024];
        while content_len == 0 || written < content_len {
            match tokio::time::timeout(Duration::from_secs(30), stream.read(&mut buf)).await {
                Ok(Ok(0)) => break,
                Ok(Ok(n)) => {
                    let _ = file.write_all(&buf[..n]).await;
                    written += n;
                }
                _ => break,
            }
        }
        let _ = file.flush().await;
        let msg = dest_path.to_string_lossy().to_string();
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            msg.len(),
            msg
        );
        let _ = stream.write_all(resp.as_bytes()).await;
    } else {
        let _ = stream
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await;
    }
    let _ = stream.shutdown().await;
}

fn default_receive_dir() -> PathBuf {
    #[cfg(target_os = "android")]
    {
        return PathBuf::from("/storage/emulated/0/Download/AutoBackupReceived");
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(profile) = std::env::var("USERPROFILE") {
            return PathBuf::from(profile)
                .join("Downloads")
                .join("AutoBackupReceived");
        }
    }
    #[cfg(not(any(target_os = "android", target_os = "windows")))]
    {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home)
                .join("Downloads")
                .join("AutoBackupReceived");
        }
    }
    std::env::temp_dir().join("AutoBackupReceived")
}

pub fn encrypt_full_bundle(payload: &FullConfigPayload, pin: &str) -> Result<String, String> {
    let clean_pin = pin.trim();
    if clean_pin.len() < 4 {
        return Err("Pairing PIN must be at least 4 characters".into());
    }
    let plain = serde_json::to_vec(payload).map_err(|e| e.to_string())?;
    let mut salt = [0u8; 16];
    let mut nonce_bytes = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut salt);
    rand::thread_rng().fill_bytes(&mut nonce_bytes);

    let key = derive_key(clean_pin, &salt);
    let cipher = ChaCha20Poly1305::new_from_slice(&key).map_err(|e| e.to_string())?;
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&nonce_bytes), plain.as_ref())
        .map_err(|_| "Encryption failed".to_string())?;

    let mut blob = Vec::with_capacity(28 + ciphertext.len());
    blob.extend_from_slice(&salt);
    blob.extend_from_slice(&nonce_bytes);
    blob.extend_from_slice(&ciphertext);
    Ok(format!(
        "AB4:{}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(blob)
    ))
}

pub fn decrypt_full_bundle(encoded: &str, pin: &str) -> Result<FullConfigPayload, String> {
    let clean = encoded.trim();
    let b64 = clean
        .strip_prefix("AB4:")
        .ok_or_else(|| "Invalid full-sync bundle format".to_string())?;
    let blob = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(b64)
        .map_err(|_| "Corrupted full-sync bundle".to_string())?;
    if blob.len() < 29 {
        return Err("Truncated full-sync bundle".into());
    }
    let (salt, rest) = blob.split_at(16);
    let (nonce_bytes, ciphertext) = rest.split_at(12);
    let key = derive_key(pin.trim(), salt);
    let cipher = ChaCha20Poly1305::new_from_slice(&key).map_err(|e| e.to_string())?;
    let plain = cipher
        .decrypt(Nonce::from_slice(nonce_bytes), ciphertext)
        .map_err(|_| "Incorrect PIN or corrupted bundle".to_string())?;
    serde_json::from_slice(&plain).map_err(|e| format!("Invalid config bundle JSON: {e}"))
}

fn derive_key(pin: &str, salt: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(pin.as_bytes());
    hasher.update(salt);
    let mut out: [u8; 32] = hasher.finalize().into();
    for _ in 0..10_000 {
        let mut h = Sha256::new();
        h.update(out);
        h.update(salt);
        out = h.finalize().into();
    }
    out
}

pub async fn import_plugins_from_bundle(
    plugins_host: &PluginHost,
    incoming: &[PluginManifest],
) -> usize {
    let mut count = 0usize;
    let dir = plugins_host.plugins_dir();
    for plugin in incoming {
        if plugin.id.trim().is_empty() {
            continue;
        }
        let pdir = dir.join(&plugin.id);
        if std::fs::create_dir_all(&pdir).is_ok() {
            if let Ok(json) = serde_json::to_string_pretty(plugin) {
                if std::fs::write(pdir.join("plugin.json"), json).is_ok() {
                    count += 1;
                }
            }
        }
    }
    let _ = plugins_host.reload().await;
    count
}

fn detect_local_ip() -> String {
    if let Ok(sock) = std::net::UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("1.1.1.1:80").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                return addr.ip().to_string();
            }
        }
    }
    "127.0.0.1".into()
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
