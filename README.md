# AutoBackup v3

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Tauri v2](https://img.shields.io/badge/Tauri-v2-24C8DB?logo=tauri&logoColor=white)](https://v2.tauri.app)
[![Rust](https://img.shields.io/badge/Core-Rust-orange?logo=rust&logoColor=white)](https://www.rust-lang.org)
[![Rclone Engine](https://img.shields.io/badge/Engine-Rclone_Daemon-3B82F6)](https://rclone.org)

**AutoBackup v3** is a ground-up native rewrite built with **Tauri v2 (Rust)** and a **persistent `rclone rcd` daemon** for **Windows, macOS, and Android** — engineered for ultra-high transfer speeds, minimal memory/CPU usage, background syncing, and long-lasting cloud sessions.

---

## Core Features

- **Native Windows, macOS & Android Apps**: Single Rust + lightweight WebView codebase with zero Electron/Node runtime overhead. Includes desktop System Tray, Close-to-Tray, Single-Instance lock, Autostart on login, and mobile-responsive bottom navigation for Android.
- **Multi-Service Move, Sync & Copy**: Transfer between any combination of endpoints (`Local ↔ Cloud`, `Cloud ↔ Cloud`, `Local ↔ Local`) across 70+ providers supported by Rclone (Google Drive, OneDrive, Dropbox, pCloud, Box, S3/R2/MinIO, WebDAV/TeraBox, SFTP, MEGA, and more).
- **Ultra-High Speed & Low Resource Usage**: Runs a persistent `rclone rcd` JSON-RPC daemon with `--use-mmap`, `--fast-list`, bounded `16M` buffers, multi-threaded streams, adaptive idle polling, and WAL-mode SQLite.
- **Runs & Syncs in the Background**: Async Tokio cron scheduler with configurable concurrency and bandwidth caps that keeps running cleanly in the background.
- **Long-Lasting Sessions**: Proactive session keep-alive manager that periodically checks connected services so OAuth2 tokens auto-refresh before expiring, plus automatic daemon restart recovery and full `rclone.conf` import/compatibility.
- **Basic Analytics**: Live throughput and active transfer tracking, 14-day daily volume chart, per-service volume breakdown, average/peak speed, success rate, and recent transfer runs.
- **Lean Core + Plugin Architecture**: Non-core features can be added as modular plugins via `plugins/<id>/plugin.json` manifests and lifecycle hooks (`on_job_start`, `on_job_complete`, `on_job_error`, `on_remote_added`).
- **Themes & i18n**: Light, Dark, and System themes with CSS tokens, plus English, Arabic (RTL), and Spanish localization.

---

## Development & Building

### Prerequisites

- [Node.js](https://nodejs.org) 20+
- [Rust & Cargo](https://rustup.rs) (stable)
- Platform WebView / SDK:
  - **Windows**: WebView2 (pre-installed on Windows 10/11) & MSVC Build Tools
  - **macOS**: Xcode Command Line Tools
  - **Android**: Android SDK + NDK (`ANDROID_HOME` & `NDK_HOME`)

### Quick Start

```bash
# Install frontend & Tauri CLI dependencies
npm install

# Download the platform rclone binary into src-tauri/binaries/
npm run download-rclone

# Run in native development mode
npm run tauri:dev
```

### Production Builds

```bash
# Windows (.exe / .msi) or macOS (.dmg)
npm run tauri:build

# Android (.apk / .aab)
node scripts/download-rclone.mjs android-arm64
npm run tauri:android:init
npm run tauri:android:build
```

Native installers and APKs are also built automatically via GitHub Actions in [`.github/workflows/build-native.yml`](.github/workflows/build-native.yml).

---

## License

MIT — see [LICENSE](LICENSE).
