use crate::models::PkceOAuthInput;
use base64::Engine as _;
use rand::Rng;
use reqwest::Client;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

struct OAuthEndpoints {
    auth_url: &'static str,
    token_url: &'static str,
    scope: &'static str,
}

fn provider_endpoints(provider: &str) -> Option<OAuthEndpoints> {
    match provider {
        "drive" => Some(OAuthEndpoints {
            auth_url: "https://accounts.google.com/o/oauth2/v2/auth",
            token_url: "https://oauth2.googleapis.com/token",
            scope: "https://www.googleapis.com/auth/drive",
        }),
        "onedrive" => Some(OAuthEndpoints {
            auth_url: "https://login.microsoftonline.com/common/oauth2/v2.0/authorize",
            token_url: "https://login.microsoftonline.com/common/oauth2/v2.0/token",
            scope: "Files.ReadWrite.All offline_access",
        }),
        "dropbox" => Some(OAuthEndpoints {
            auth_url: "https://www.dropbox.com/oauth2/authorize",
            token_url: "https://api.dropboxapi.com/oauth2/token",
            scope: "",
        }),
        "box" => Some(OAuthEndpoints {
            auth_url: "https://account.box.com/api/oauth2/authorize",
            token_url: "https://api.box.com/oauth2/token",
            scope: "",
        }),
        "pcloud" => Some(OAuthEndpoints {
            auth_url: "https://my.pcloud.com/oauth2/authorize",
            token_url: "https://api.pcloud.com/oauth2_token",
            scope: "",
        }),
        _ => None,
    }
}

/// Executes an OAuth 2.0 PKCE (S256) loopback flow using either:
/// 1. A user-provided Client ID (+ optional Client Secret) for private quota, OR
/// 2. A stateless OAuth Broker URL (e.g. Cloudflare Worker) that keeps client secrets out of the open-source binary.
///
/// Returns an rclone-compatible JSON token string ready to store in `rclone.conf`.
pub async fn run_pkce_oauth(input: &PkceOAuthInput) -> Result<String, String> {
    let provider = input.provider_type.trim();
    let endpoints = provider_endpoints(provider)
        .ok_or_else(|| format!("PKCE OAuth is not configured for provider '{provider}'"))?;

    let broker = input
        .broker_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let custom_client_id = input
        .client_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if broker.is_none() && custom_client_id.is_none() {
        return Err("NO_CLIENT_OR_BROKER".into());
    }

    // Bind ephemeral localhost callback server
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("Failed to start OAuth callback listener: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| e.to_string())?
        .port();
    let redirect_uri = format!("http://127.0.0.1:{port}/callback");

    // Generate PKCE verifier, S256 challenge, and CSRF state
    let verifier: String = rand::thread_rng()
        .sample_iter(&rand::distributions::Alphanumeric)
        .take(64)
        .map(char::from)
        .collect();
    let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(Sha256::digest(verifier.as_bytes()));
    let state: String = rand::thread_rng()
        .sample_iter(&rand::distributions::Alphanumeric)
        .take(24)
        .map(char::from)
        .collect();

    let auth_url = if let Some(broker_base) = broker {
        let base = broker_base.trim_end_matches('/');
        format!(
            "{base}/auth/{provider}?redirect_uri={}&state={}&code_challenge={}&code_challenge_method=S256",
            url_encode(&redirect_uri),
            url_encode(&state),
            url_encode(&challenge)
        )
    } else {
        let cid = custom_client_id.unwrap();
        let mut url = format!(
            "{}?response_type=code&client_id={}&redirect_uri={}&state={}&code_challenge={}&code_challenge_method=S256",
            endpoints.auth_url,
            url_encode(cid),
            url_encode(&redirect_uri),
            url_encode(&state),
            url_encode(&challenge)
        );
        if !endpoints.scope.is_empty() {
            url.push_str(&format!("&scope={}", url_encode(endpoints.scope)));
        }
        if provider == "drive" {
            url.push_str("&access_type=offline&prompt=consent");
        } else if provider == "dropbox" {
            url.push_str("&token_access_type=offline");
        }
        url
    };

    open_system_browser(&auth_url)?;

    // Wait up to 3 minutes for the browser callback
    let (mut stream, _) = tokio::time::timeout(Duration::from_secs(180), listener.accept())
        .await
        .map_err(|_| "Timed out waiting for OAuth sign-in in browser".to_string())?
        .map_err(|e| format!("Callback accept error: {e}"))?;

    let mut buf = [0u8; 8192];
    let n = stream
        .read(&mut buf)
        .await
        .map_err(|e| format!("Failed reading OAuth callback: {e}"))?;
    let req_str = String::from_utf8_lossy(&buf[..n]);
    let first_line = req_str.lines().next().unwrap_or("");
    let path_and_query = first_line.split_whitespace().nth(1).unwrap_or("");
    let query = path_and_query.split_once('?').map(|(_, q)| q).unwrap_or("");
    let params = parse_query(query);

    let html_ok = "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\n\r\n\
        <!doctype html><html><body style='font-family:system-ui;display:grid;place-items:center;height:100vh;margin:0;background:#0b0f17;color:#f1f5f9'>\
        <div style='text-align:center'><h2>AutoBackup Connected</h2><p>You can close this browser tab and return to AutoBackup.</p></div></body></html>";
    let _ = stream.write_all(html_ok.as_bytes()).await;
    let _ = stream.shutdown().await;

    if let Some(err) = params.get("error") {
        return Err(format!("OAuth denied: {err}"));
    }
    if params.get("state").map(String::as_str) != Some(state.as_str()) {
        return Err("OAuth state mismatch (possible CSRF)".into());
    }

    // If stateless broker already returned a token payload directly:
    if let Some(raw_token) = params.get("token") {
        return Ok(raw_token.clone());
    }

    let code = params
        .get("code")
        .ok_or_else(|| "OAuth callback missing authorization code".to_string())?;

    let client = Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())?;

    let token_url = if provider == "pcloud"
        && input
            .hostname
            .as_deref()
            .unwrap_or("")
            .contains("eapi.pcloud.com")
    {
        "https://eapi.pcloud.com/oauth2_token"
    } else {
        endpoints.token_url
    };

    let token_json: Value = if let Some(broker_base) = broker {
        let base = broker_base.trim_end_matches('/');
        let resp = client
            .post(format!("{base}/token/{provider}"))
            .json(&json!({
                "code": code,
                "redirect_uri": redirect_uri,
                "code_verifier": verifier,
                "hostname": input.hostname
            }))
            .send()
            .await
            .map_err(|e| format!("Broker token exchange failed: {e}"))?;
        resp.json()
            .await
            .map_err(|e| format!("Invalid broker token JSON: {e}"))?
    } else {
        let mut form = vec![
            ("grant_type", "authorization_code".to_string()),
            ("code", code.clone()),
            ("redirect_uri", redirect_uri),
            ("client_id", custom_client_id.unwrap().to_string()),
            ("code_verifier", verifier),
        ];
        if let Some(secret) = input
            .client_secret
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            form.push(("client_secret", secret.to_string()));
        }
        let resp = client
            .post(token_url)
            .form(&form)
            .send()
            .await
            .map_err(|e| format!("Token exchange network error: {e}"))?;
        let status = resp.status();
        let val: Value = resp
            .json()
            .await
            .map_err(|e| format!("Invalid token JSON: {e}"))?;
        if !status.is_success() {
            return Err(format!("Token exchange failed ({status}): {val}"));
        }
        val
    };

    // Normalize into rclone's expected token JSON format
    let access_token = token_json
        .get("access_token")
        .and_then(|v| v.as_str())
        .ok_or_else(|| format!("Token response missing access_token: {token_json}"))?;
    let refresh_token = token_json
        .get("refresh_token")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let token_type = token_json
        .get("token_type")
        .and_then(|v| v.as_str())
        .unwrap_or("Bearer");
    let expires_in = token_json
        .get("expires_in")
        .and_then(|v| v.as_i64())
        .unwrap_or(3600);
    let expiry = (chrono::Utc::now() + chrono::Duration::seconds(expires_in)).to_rfc3339();

    let normalized = json!({
        "access_token": access_token,
        "token_type": token_type,
        "refresh_token": refresh_token,
        "expiry": expiry
    });

    Ok(normalized.to_string())
}

fn open_system_browser(url: &str) -> Result<(), String> {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        open::that(url).map_err(|e| format!("Failed to open browser: {e}"))
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = url;
        Err("Open browser is handled by native mobile intent".into())
    }
}

fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(val) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(val);
                i += 3;
                continue;
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn parse_query(q: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in q.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(url_decode(k), url_decode(v));
        }
    }
    map
}
