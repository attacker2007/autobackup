#!/usr/bin/env node
/**
 * Cross-platform Rclone binary fetcher for AutoBackup v3.
 * Downloads the latest stable rclone binary for Windows, macOS (arm64/x64),
 * Linux, or Android (arm64) into src-tauri/binaries/ with Tauri target-triple naming.
 */
import fs from "node:fs";
import path from "node:path";
import https from "node:https";
import zlib from "node:zlib";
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
    // Official Android NDK CGO binary (uses Android native Bionic DNS & system CA certs, avoiding Linux /etc/resolv.conf 500 errors)
    url: "https://beta.rclone.org/v1.72.0/testbuilds/rclone-android-21-armv8a.gz",
    out: "rclone-aarch64-linux-android",
    inner: "rclone",
    isGzip: true,
    dynamicAndroid: true,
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

function fetchText(url) {
  return new Promise((resolve, reject) => {
    https
      .get(url, (res) => {
        if (res.statusCode >= 300 && res.statusCode < 400 && res.headers.location) {
          return fetchText(res.headers.location).then(resolve, reject);
        }
        if (res.statusCode !== 200) {
          return reject(new Error(`HTTP ${res.statusCode} for ${url}`));
        }
        let data = "";
        res.on("data", (c) => (data += c));
        res.on("end", () => resolve(data));
      })
      .on("error", reject);
  });
}

let downloadUrl = spec.url;
if (spec.dynamicAndroid) {
  try {
    const versionText = (await fetchText("https://downloads.rclone.org/version.txt")).trim();
    const ver = versionText.split(/\s+/)[1];
    if (ver && ver.startsWith("v")) {
      downloadUrl = `https://beta.rclone.org/${ver}/testbuilds/rclone-android-21-armv8a.gz`;
    }
  } catch {
    // Fall back to pinned Android NDK release URL
  }
}

if (spec.isGzip) {
  const tmpGz = path.join(binDir, `rclone-${key}.gz`);
  console.log(`[rclone] Downloading native Android binary ${downloadUrl} ...`);
  await download(downloadUrl, tmpGz);
  const compressed = fs.readFileSync(tmpGz);
  const decompressed = zlib.gunzipSync(compressed);
  fs.writeFileSync(outPath, decompressed);
  if (process.platform !== "win32") {
    fs.chmodSync(outPath, 0o755);
  }
  fs.rmSync(tmpGz, { force: true });
  console.log(`[rclone] Installed native Android binary -> ${outPath}`);
  process.exit(0);
}

const tmpZip = path.join(binDir, `rclone-${key}.zip`);
const tmpDir = path.join(binDir, `_extract_${key}`);

console.log(`[rclone] Downloading ${downloadUrl} ...`);
await download(downloadUrl, tmpZip);

fs.rmSync(tmpDir, { recursive: true, force: true });
fs.mkdirSync(tmpDir, { recursive: true });

if (process.platform === "win32") {
  execSync(`tar -xf "${tmpZip}" -C "${tmpDir}"`);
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
