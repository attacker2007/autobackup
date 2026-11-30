use crate::models::PairingExport;
use base64::Engine as _;
use chacha20poly1305::{
    aead::{Aead, KeyInit},
    ChaCha20Poly1305, Nonce,
};
use qrcode::{render::svg, QrCode};
use rand::RngCore;
use sha2::{Digest, Sha256};
use std::path::Path;

const PAIRING_PREFIX: &str = "AB3:";
const KDF_ROUNDS: u32 = 80_000;

/// Derives a 256-bit key from a user PIN and random 16-byte salt using iterated SHA-256.
fn derive_key(pin: &str, salt: &[u8; 16]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(salt);
    hasher.update(pin.trim().as_bytes());
    let mut key: [u8; 32] = hasher.finalize().into();

    for _ in 0..KDF_ROUNDS {
        let mut h = Sha256::new();
        h.update(key);
        h.update(salt);
        key = h.finalize().into();
    }
    key
}

/// Exports selected (or all) remotes from `rclone.conf` into a PIN-encrypted `AB3:...`
/// string + crisp SVG QR code for instant Desktop ↔ Android linking.
pub fn export_pairing_bundle(
    rclone_conf: &Path,
    pin: &str,
    selected_remotes: Option<Vec<String>>,
) -> Result<PairingExport, String> {
    if pin.trim().len() < 4 {
        return Err("PIN must be at least 4 characters".into());
    }

    let raw = std::fs::read_to_string(rclone_conf)
        .map_err(|e| format!("Could not read rclone.conf: {e}"))?;

    let (filtered, count) = filter_ini_sections(&raw, selected_remotes.as_deref());
    if count == 0 {
        return Err("No services found to export".into());
    }

    let mut salt = [0u8; 16];
    let mut nonce_bytes = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut salt);
    rand::thread_rng().fill_bytes(&mut nonce_bytes);

    let key = derive_key(pin, &salt);
    let cipher = ChaCha20Poly1305::new((&key).into());
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&nonce_bytes), filtered.as_bytes())
        .map_err(|_| "Encryption failed".to_string())?;

    let mut packed = Vec::with_capacity(16 + 12 + ciphertext.len());
    packed.extend_from_slice(&salt);
    packed.extend_from_slice(&nonce_bytes);
    packed.extend_from_slice(&ciphertext);

    let payload = format!(
        "{PAIRING_PREFIX}{}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(packed)
    );

    // Render SVG QR code if within QR capacity (~2950 chars); otherwise return empty SVG and use copy/paste code
    let qr_svg = if payload.len() <= 2400 {
        QrCode::new(payload.as_bytes())
            .map(|code| {
                code.render::<svg::Color>()
                    .min_dimensions(220, 220)
                    .dark_color(svg::Color("#0f172a"))
                    .light_color(svg::Color("#ffffff"))
                    .build()
            })
            .unwrap_or_default()
    } else {
        String::new()
    };

    Ok(PairingExport {
        payload,
        qr_svg,
        remote_count: count,
    })
}

/// Decrypts an `AB3:...` pairing bundle with the user's PIN and merges the remotes into `rclone.conf`.
pub fn import_pairing_bundle(
    rclone_conf: &Path,
    payload: &str,
    pin: &str,
) -> Result<usize, String> {
    let trimmed = payload.trim();
    let encoded = trimmed
        .strip_prefix(PAIRING_PREFIX)
        .ok_or_else(|| "Invalid pairing code (must start with AB3:)".to_string())?;

    let packed = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(encoded)
        .map_err(|_| "Corrupted pairing code".to_string())?;
    if packed.len() < 29 {
        return Err("Pairing code is incomplete".into());
    }

    let mut salt = [0u8; 16];
    salt.copy_from_slice(&packed[0..16]);
    let nonce = Nonce::from_slice(&packed[16..28]);
    let ciphertext = &packed[28..];

    let key = derive_key(pin, &salt);
    let cipher = ChaCha20Poly1305::new((&key).into());
    let plaintext = cipher
        .decrypt(nonce, ciphertext)
        .map_err(|_| "Incorrect PIN or corrupted pairing code".to_string())?;

    let incoming = String::from_utf8(plaintext)
        .map_err(|_| "Decrypted pairing content is not valid UTF-8".to_string())?;

    let existing = std::fs::read_to_string(rclone_conf).unwrap_or_default();
    let existing_names = extract_section_names(&existing);

    let mut merged = existing;
    if !merged.is_empty() && !merged.ends_with('\n') {
        merged.push('\n');
    }

    let mut imported = 0usize;
    let mut in_section = false;
    let mut skip = false;

    for line in incoming.lines() {
        let t = line.trim();
        if t.starts_with('[') && t.ends_with(']') {
            let name = t[1..t.len() - 1].trim().to_string();
            skip = existing_names.contains(&name);
            in_section = true;
            if !skip {
                imported += 1;
                merged.push('\n');
                merged.push_str(line);
                merged.push('\n');
            }
        } else if in_section && !skip {
            merged.push_str(line);
            merged.push('\n');
        }
    }

    if let Some(parent) = rclone_conf.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::write(rclone_conf, merged)
        .map_err(|e| format!("Failed to save imported services: {e}"))?;
    Ok(imported)
}

fn extract_section_names(ini: &str) -> Vec<String> {
    ini.lines()
        .filter_map(|line| {
            let t = line.trim();
            if t.starts_with('[') && t.ends_with(']') {
                Some(t[1..t.len() - 1].trim().to_string())
            } else {
                None
            }
        })
        .collect()
}

fn filter_ini_sections(ini: &str, allowed: Option<&[String]>) -> (String, usize) {
    let mut out = String::new();
    let mut count = 0usize;
    let mut keep = false;

    for line in ini.lines() {
        let t = line.trim();
        if t.starts_with('[') && t.ends_with(']') {
            let name = t[1..t.len() - 1].trim();
            keep = match allowed {
                Some(list) if !list.is_empty() => list.iter().any(|s| s == name),
                _ => true,
            };
            if keep {
                count += 1;
                if !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(line);
                out.push('\n');
            }
        } else if keep {
            out.push_str(line);
            out.push('\n');
        }
    }
    (out, count)
}
