export interface ErrorGuidance {
  title: string;
  steps: string[];
  raw: string;
}

/**
 * Converts raw Rust / Rclone / Network / Android error strings into plain-language
 * context with concrete step-by-step recovery guidance.
 */
export function diagnoseError(err: unknown): ErrorGuidance {
  const raw = String(err ?? "Unknown error");
  const lower = raw.toLowerCase();

  if (lower.includes("rclone") && (lower.includes("not found") || lower.includes("failed to spawn") || lower.includes("not initialized") || lower.includes("daemon"))) {
    return {
      title: "Background sync engine is not running",
      steps: [
        "Open Settings → Engine and click 'Restart Engine'.",
        "If running from source, run 'npm run download-rclone' to fetch the platform binary.",
        "On Android, reinstall the latest signed APK from GitHub Releases so librclone.so is unpacked.",
      ],
      raw,
    };
  }

  if (lower.includes("pcloud") || lower.includes("eapi.pcloud") || lower.includes("2000") || lower.includes("log in failed")) {
    return {
      title: "pCloud region or authentication mismatch",
      steps: [
        "Make sure you selected the correct pCloud Data Region: EU accounts MUST use 'EU (eapi.pcloud.com)' and US accounts MUST use 'US (api.pcloud.com)'.",
        "If OAuth sign-in is blocked on your device, switch Provider to 'pCloud (WebDAV)' and use https://ewebdav.pcloud.com (EU) or https://webdav.pcloud.com (US) with your pCloud email & password.",
        "If 2FA is enabled on pCloud WebDAV, use an app-specific password or link via Desktop + QR Device Pairing.",
      ],
      raw,
    };
  }

  if (lower.includes("os error 112") || lower.includes("not enough space on the disk") || lower.includes("not enough local disk space")) {
    return {
      title: "Not enough local disk space for temporary ZIP archive",
      steps: [
        "Your cloud storage is fine — this error occurred on your local drive while creating the temporary .zip file before uploading.",
        "Free up space on your local drive, or edit this job and uncheck 'Zip folder before uploading' to upload files directly without needing local temp space.",
      ],
      raw,
    };
  }

  if (lower.includes("not enough storage") || lower.includes("storagequotaexceeded") || lower.includes("quota exceeded") || lower.includes("insufficient_space")) {
    return {
      title: "Not enough storage space at destination",
      steps: [
        "Free up space on the destination cloud or local drive (on Google Drive, remember to also empty the Trash so freed space counts immediately).",
        "Enable the 'Ultra-Compact Archiver & Retention' plugin and turn on 'Zip folder before uploading' to shrink your backup size.",
        "Open Services and click 'Verify Session' to confirm your updated available storage, then run the job again.",
      ],
      raw,
    };
  }

  if (lower.includes("project_number") || lower.includes("google cloud storage") || lower.includes("storage.googleapis") || (lower.includes("bucket") && lower.includes("403"))) {
    return {
      title: "Google Cloud Storage could not be browsed",
      steps: [
        "Google Cloud Storage requires your GCP Project Number (project_number) in the service config to list buckets at the root.",
        "Ensure your Google account or service account has the 'Storage Object Viewer' / 'Storage Admin' IAM role on the bucket.",
        "If you meant personal Google Drive instead of Google Cloud Storage, connect the 'Google Drive' provider in Services.",
      ],
      raw,
    };
  }

  if (lower.includes("does not exist yet") || lower.includes("directory not found") || lower.includes("source path does not exist")) {
    return {
      title: "Folder or file path not found",
      steps: [
        "If browsing '/AutoBackup' on a cloud service, run a backup job first so the folder is created, or click 'Root' to browse existing folders.",
        "If creating or running a job, verify the local file/folder still exists and hasn't been moved or renamed.",
      ],
      raw,
    };
  }

  if (lower.includes("403") || lower.includes("forbidden") || lower.includes("insufficientpermissions")) {
    return {
      title: "Cloud access forbidden (HTTP 403)",
      steps: [
        "Your cloud account or OAuth token does not have permission to read or list this folder/bucket.",
        "Open Services, click 'Verify Session', or reconnect the service with full read/write permissions.",
      ],
      raw,
    };
  }

  if (lower.includes("box") && (lower.includes("500") || lower.includes("invalid_grant") || lower.includes("token") || lower.includes("couldn't fetch"))) {
    return {
      title: "Box session token expired or invalidated (HTTP 500)",
      steps: [
        "Box uses single-use rotating refresh tokens: if you paired the same Box login to both Desktop and Android, whichever device refreshes first invalidates the other device's token.",
        "To use Box on both devices, remove Box on Android and connect it with a fresh OAuth sign-in (or separate rclone authorize token) dedicated to that device.",
        "If only using Box on one device, click 'Verify Session' or reconnect Box in Services.",
      ],
      raw,
    };
  }

  if (lower.includes("udp 53318") || lower.includes("nearby device") || lower.includes("address already in use")) {
    return {
      title: "Nearby LAN discovery could not connect",
      steps: [
        "Make sure both devices are on the exact same Wi-Fi network (not Guest Wi-Fi or cellular data).",
        "Some routers block UDP broadcast packets — use the Direct IP:Port box in Nearby Devices and enter the IP:Port shown on the broadcasting device.",
        "On Windows, allow AutoBackup through Windows Defender Firewall for Private networks.",
      ],
      raw,
    };
  }

  if (lower.includes("oauth") || lower.includes("token") || lower.includes("401") || lower.includes("invalid_grant") || lower.includes("unauthorized") || lower.includes("mobile intent")) {
    return {
      title: "Cloud authentication needs attention",
      steps: [
        "For OAuth clouds (Google Drive, OneDrive, Dropbox) on Android/tablets, install the 'QR Device Pairing' plugin to link from Desktop in 1 scan, OR paste a token generated via 'rclone authorize'.",
        "Alternatively, use a Zero-OAuth service (Cloudflare R2, Backblaze B2, WebDAV, SFTP) which needs no browser sign-in.",
        "If an existing session expired, open Services and click 'Verify Session' or reconnect the service.",
      ],
      raw,
    };
  }

  if (lower.includes("permission denied") || lower.includes("access is denied") || lower.includes("eacces")) {
    return {
      title: "Folder or file permission denied",
      steps: [
        "Verify the selected folder exists and your user account has read/write access.",
        "On Android, grant AutoBackup 'All Files Access' in Android Settings → Apps → AutoBackup → Permissions.",
        "On macOS, grant Full Disk Access if syncing protected folders like Desktop or Documents.",
      ],
      raw,
    };
  }

  if (lower.includes("no such host") || lower.includes("network") || lower.includes("timeout") || lower.includes("connection refused")) {
    return {
      title: "Network or server unreachable",
      steps: [
        "Check your internet connection and verify any VPN or firewall is not blocking the cloud endpoint.",
        "Double-check the Server URL / Endpoint URL in the service configuration.",
        "Retry once your connection is stable — AutoBackup will resume partial transfers automatically.",
      ],
      raw,
    };
  }

  if (lower.includes("pin") || lower.includes("corrupted pairing") || lower.includes("ab3:")) {
    return {
      title: "Could not decrypt pairing code",
      steps: [
        "Confirm the pairing code starts with 'AB3:' and was copied completely.",
        "Re-enter the exact PIN used when generating the QR/code on the source device.",
      ],
      raw,
    };
  }

  if (lower.includes("max concurrent")) {
    return {
      title: "Concurrent job limit reached",
      steps: [
        "Wait for a running transfer to finish, or stop an active job.",
        "You can raise 'Max Concurrent Jobs' in Settings → Speed & Resource Limits.",
      ],
      raw,
    };
  }

  return {
    title: "Operation could not be completed",
    steps: [
      "Review the technical details below and verify your paths, service name, and credentials.",
      "If the issue persists, click 'Restart Engine' in Settings and retry.",
    ],
    raw,
  };
}
