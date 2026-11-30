# AutoBackup v3

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Release](https://img.shields.io/github/v/release/attacker2007/autobackup)](https://github.com/attacker2007/autobackup/releases)
[![Tauri v2](https://img.shields.io/badge/Tauri-v2-24C8DB?logo=tauri&logoColor=white)](https://v2.tauri.app)
[![Rust](https://img.shields.io/badge/Core-Rust-orange?logo=rust&logoColor=white)](https://www.rust-lang.org)

**AutoBackup v3** is a fast, ultra-low-resource native multi-service sync, move, and transfer application for **Windows**, **macOS**, and **Android**. Built with **Tauri v2 (Rust)** and a persistent **`rclone rcd` daemon**, it keeps your cloud sessions alive, runs scheduled transfers reliably in the background, and stays lean through a built-in standalone plugin system.

---

## Download & Install

Grab the latest pre-built installer for your platform from [GitHub Releases](https://github.com/attacker2007/autobackup/releases):

| Platform | Download | Notes |
| --- | --- | --- |
| **Windows (x64)** | `AutoBackup_*_x64-setup.exe` or `.msi` | Native WebView2 app with System Tray & Autostart |
| **macOS (Apple Silicon / Intel)** | `AutoBackup_*_aarch64.dmg` / `x64.dmg` | Native WKWebView app with Menu Bar Tray |
| **Android (arm64)** | `AutoBackup_android-arm64.apk` | Signed & aligned APK with bundled `librclone.so` |

> **Safe Upgrades:** All jobs, connected services (`rclone.conf`), plugins, and transfer analytics are stored in your OS app-data directory outside the application binary, and an automatic database backup (`autobackup_v3.db.bak`) is created on every launch. Updating AutoBackup never wipes your data.

---

## What's in the Core

- **Multi-Service Move, Sync & Copy**: Transfer between any combination of endpoints (`Local ↔ Cloud`, `Cloud ↔ Cloud`, `Local ↔ Local`) across 70+ providers (Google Drive, OneDrive, Dropbox, pCloud, Box, Cloudflare R2, Backblaze B2, AWS S3, MinIO, Nextcloud/WebDAV, SFTP, MEGA).
- **Ultra-High Speed, Tiny Footprint**: Persistent `rclone rcd` JSON-RPC daemon with `--use-mmap`, `--fast-list`, bounded `16M` memory buffers, multi-threaded streams, and WAL-mode SQLite.
- **Reliable Local-Time Background Scheduling**: Async Tokio scheduler evaluates cron schedules in your device's local timezone (5-second precision) and keeps syncing in the background when minimized to tray.
- **Long-Lasting Cloud Sessions**: Proactive keep-alive probes refresh OAuth2 tokens automatically before they expire, plus automatic daemon watchdog recovery.
- **Basic Analytics**: Live throughput, active file progress, 14-day daily volume chart, per-service breakdown, average/peak speed, and success rate.
- **Actionable Error Guidance & Built-In Hints**: Hover/tap `?` hints explain technical settings, hover tooltips describe every action button, and errors include plain-language fix steps.
- **Automatic Update Notifications**: Checks GitHub Releases on launch and notifies you when a newer version is ready without touching your data.
- **Themes & Localization**: Light, Dark, and System themes, plus English, Arabic (RTL), and Spanish.

---

## Standalone Plugin Store

AutoBackup keeps the core minimal by making optional features installable as standalone plugins right from **Settings → Plugins** (works identically on Windows, macOS, and Android — no manual folder digging required):

- **Zero-Knowledge Encrypted Vaults (`crypt-vault`)**: Client-side file & filename encryption (`rclone crypt`) on top of any cloud service.
- **Dry-Run Change Preview (`dry-run-preview`)**: Simulate any job before running it so you can inspect planned transfers/deletes safely.
- **Checksum Integrity Verifier (`integrity-verifier`)**: Run `rclone check` to verify remote files match source checksums.
- **Encrypted QR Device Pairing (`qr-device-pairing`)**: Export connected services as a PIN-encrypted QR code (`AB3:...`) to link Desktop ↔ Android in seconds.
- **Webhook Alerts (`webhook-alerts`)**: Send completion and failure alerts to Discord, Slack, `ntfy.sh`, or custom HTTP webhooks.

You can also install third-party plugins in one click by pasting a `plugin.json` URL or importing a local `.json` manifest.

---

## Easy Cloud Linking (Especially on Android)

1. **Zero-OAuth Services (Fastest)**: Connect **Cloudflare R2**, **Backblaze B2**, **AWS S3 / MinIO**, **Nextcloud / WebDAV**, or **SFTP** directly with your keys/URL — no browser OAuth required.
2. **Desktop → Android QR Pairing**: Link Google Drive, OneDrive, or Dropbox once on Windows/macOS, enable the **QR Device Pairing** plugin, generate a PIN-protected QR/code, and import it on Android in seconds.
3. **OAuth PKCE & Optional Edge Broker**: Supports OAuth 2.0 PKCE with optional custom Client ID (dedicated quota) or a self-hosted stateless Cloudflare Worker broker ([workers/oauth-broker/worker.js](workers/oauth-broker/worker.js)).
4. **Import Existing `rclone.conf`**: One-click import from any existing Rclone or AutoBackup v2 configuration.

---

## Build from Source

```bash
# Install frontend & Tauri CLI dependencies
npm install

# Download the rclone binary for your OS
npm run download-rclone

# Run in native dev mode
npm run tauri:dev

# Build production installer
npm run tauri:build
```

For Android builds (requires Android SDK + NDK):

```bash
node scripts/download-rclone.mjs android-arm64
npm run tauri:android:init
npm run tauri:android:build -- --apk --target aarch64
```

---

## License

MIT — see [LICENSE](LICENSE).
