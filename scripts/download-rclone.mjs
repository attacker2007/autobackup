#!/usr/bin/env node
/**
 * Cross-platform Rclone binary fetcher for AutoBackup v3.
 * Downloads the latest stable rclone binary for Windows, macOS (arm64/x64),
 * Linux, or Android (arm64) into src-tauri/binaries/ with Tauri target-triple naming.
 */
import fs from "node:fs";
import path from "node:path";
import https from "node:https";
import { execSync } from "node:child_process";

const TARGETS = {
  "win32-x64": {
    url: "https://downloads.rclone.org/rclone-current-windows-amd64.zip",
    out: "rclone-x86_64-pc-windows-msvc.exe",
    inner: "rclone.exe",
  },
  "darwin-arm64": {
    url: "https://downloads.rclone.org/rclone-current-osx-arm64.zip",
    out: "rclone-aarch64-apple-darwin",
    inner: "rclone",
  },
  "darwin-x64": {
    url: "https://downloads.rclone.org/rclone-current-osx-amd64.zip",
    out: "rclone-x86_64-apple-darwin",
    inner: "rclone",
  },
  "linux-x64": {
    url: "https://downloads.rclone.org/rclone-current-linux-amd64.zip",
    out: "rclone-x86_64-unknown-linux-gnu",
    inner: "rclone",
  },
  "android-arm64": {
    url: "https://downloads.rclone.org/rclone-current-linux-arm64.zip",
    out: "rclone-aarch64-linux-android",
    inner: "rclone",
  },
};

const argTarget = process.argv[2];
const key = argTarget || `${process.platform}-${process.arch}`;
const spec = TARGETS[key];

if (!spec) {
  console.error(`Unsupported target: ${key}. Valid: ${Object.keys(TARGETS).join(", ")}`);
  process.exit(1);
}

const binDir = path.resolve("src-tauri", "binaries");
fs.mkdirSync(binDir, { recursive: true });
const outPath = path.join(binDir, spec.out);

if (fs.existsSync(outPath) && !process.argv.includes("--force")) {
  console.log(`[rclone] Already exists: ${outPath}`);
  process.exit(0);
}

function download(url, dest) {
  return new Promise((resolve, reject) => {
    https
      .get(url, (res) => {
        if (res.statusCode >= 300 && res.statusCode < 400 && res.headers.location) {
          return download(res.headers.location, dest).then(resolve, reject);
        }
        if (res.statusCode !== 200) {
          return reject(new Error(`HTTP ${res.statusCode} for ${url}`));
        }
        const file = fs.createWriteStream(dest);
        res.pipe(file);
        file.on("finish", () => file.close(resolve));
      })
      .on("error", reject);
  });
}

const tmpZip = path.join(binDir, `rclone-${key}.zip`);
const tmpDir = path.join(binDir, `_extract_${key}`);

console.log(`[rclone] Downloading ${spec.url} ...`);
await download(spec.url, tmpZip);

fs.rmSync(tmpDir, { recursive: true, force: true });
fs.mkdirSync(tmpDir, { recursive: true });

if (process.platform === "win32") {
  execSync(`powershell -Command "Expand-Archive -Path '${tmpZip}' -DestinationPath '${tmpDir}' -Force"`);
} else {
  execSync(`unzip -q -o "${tmpZip}" -d "${tmpDir}"`);
}

function findFile(dir, name) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      const found = findFile(full, name);
      if (found) return found;
    } else if (entry.name === name) {
      return full;
    }
  }
  return null;
}

const extracted = findFile(tmpDir, spec.inner);
if (!extracted) {
  throw new Error(`Could not locate ${spec.inner} inside archive`);
}

fs.copyFileSync(extracted, outPath);
if (process.platform !== "win32") {
  fs.chmodSync(outPath, 0o755);
}

fs.rmSync(tmpDir, { recursive: true, force: true });
fs.rmSync(tmpZip, { force: true });
console.log(`[rclone] Installed -> ${outPath}`);
