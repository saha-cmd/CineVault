use crate::db::{utc_now_iso, Database};
use crate::media_service::resilient_client_builder;
use chrono::Utc;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const GOOGLE_AUTH_ENDPOINT: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const GOOGLE_TOKEN_ENDPOINT: &str = "https://oauth2.googleapis.com/token";
const GOOGLE_DRIVE_FILES_ENDPOINT: &str = "https://www.googleapis.com/drive/v3/files";
const GOOGLE_DRIVE_UPLOAD_ENDPOINT: &str = "https://www.googleapis.com/upload/drive/v3/files";
const GOOGLE_DRIVE_ABOUT_ENDPOINT: &str = "https://www.googleapis.com/drive/v3/about";
const GOOGLE_DRIVE_SCOPE: &str = "https://www.googleapis.com/auth/drive.file";
const DRIVE_FOLDER_NAME: &str = "CineVault";
const DRIVE_LIBRARY_FILENAME: &str = "cinevault_library.json";
const OAUTH_LOOPBACK_TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct GoogleDriveTokens {
    #[serde(default)]
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: String,
    #[serde(default)]
    pub expires_at_epoch: i64,
    #[serde(default)]
    pub account_email: String,
    #[serde(default)]
    pub drive_folder_id: String,
    #[serde(default)]
    pub drive_file_id: String,
    #[serde(default)]
    pub last_synced_at: String,
}

impl GoogleDriveTokens {
    pub fn is_access_token_expiring(&self, now_epoch: i64) -> bool {
        self.access_token.trim().is_empty() || self.expires_at_epoch <= now_epoch + 60
    }
}

#[derive(Debug, Clone)]
pub struct DriveSyncSummary {
    pub pulled_updates: usize,
    pub applied_deletes: usize,
    pub synced_at: String,
    pub account_email: String,
}

#[derive(Debug, Deserialize)]
struct OAuthTokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: i64,
}

#[derive(Debug, Deserialize)]
struct DriveFilesListResponse {
    #[serde(default)]
    files: Vec<DriveFileMetadata>,
}

#[derive(Debug, Deserialize)]
struct DriveFileMetadata {
    id: String,
    #[serde(default)]
    trashed: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct DriveAboutResponse {
    #[serde(default)]
    user: Option<DriveAboutUser>,
}

#[derive(Debug, Deserialize)]
struct DriveAboutUser {
    #[serde(rename = "emailAddress", default)]
    email_address: String,
}

pub fn load_tokens(path: &Path) -> Result<Option<GoogleDriveTokens>, String> {
    if !path.exists() {
        return Ok(None);
    }
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("Failed to read Google Drive tokens file: {e}"))?;
    if raw.trim().is_empty() {
        return Ok(None);
    }
    let tokens: GoogleDriveTokens = serde_json::from_str(&raw)
        .map_err(|e| format!("Failed to parse Google Drive tokens file: {e}"))?;
    Ok(Some(tokens))
}

pub fn save_tokens(path: &Path, tokens: &GoogleDriveTokens) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create token directory: {e}"))?;
        }
    }
    let json = serde_json::to_string_pretty(tokens)
        .map_err(|e| format!("Failed to serialize Google Drive tokens: {e}"))?;
    fs::write(path, json).map_err(|e| format!("Failed to save Google Drive tokens: {e}"))
}

pub fn delete_tokens(path: &Path) -> Result<(), String> {
    if path.exists() {
        fs::remove_file(path)
            .map_err(|e| format!("Failed to remove Google Drive tokens file: {e}"))?;
    }
    Ok(())
}

/// Generate a 64-character cryptographic PKCE `code_verifier`, its `S256` `code_challenge`,
/// and a random URL-safe `state` token.
pub fn generate_pkce_and_state() -> Result<(String, String, String), String> {
    // 48 random bytes -> 64 Base64URL-no-pad characters (RFC 7636 unreserved set)
    let mut verifier_bytes = [0u8; 48];
    fill_crypto_random(&mut verifier_bytes)?;
    let code_verifier = base64url_encode_nopad(&verifier_bytes);
    let code_challenge = compute_pkce_s256_challenge(&code_verifier);

    let mut state_bytes = [0u8; 24];
    fill_crypto_random(&mut state_bytes)?;
    let state = base64url_encode_nopad(&state_bytes);

    Ok((code_verifier, code_challenge, state))
}

pub fn compute_pkce_s256_challenge(code_verifier: &str) -> String {
    let digest = Sha256::digest(code_verifier.as_bytes());
    base64url_encode_nopad(&digest)
}

pub fn base64url_encode_nopad(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let mut i = 0;
    while i < input.len() {
        let b0 = input[i];
        let b1 = if i + 1 < input.len() { input[i + 1] } else { 0 };
        let b2 = if i + 2 < input.len() { input[i + 2] } else { 0 };

        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if i + 1 < input.len() {
            out.push(TABLE[(((b1 & 0x0F) << 2) | (b2 >> 6)) as usize] as char);
        }
        if i + 2 < input.len() {
            out.push(TABLE[(b2 & 0x3F) as usize] as char);
        }
        i += 3;
    }
    out
}

#[cfg(windows)]
fn fill_crypto_random(buf: &mut [u8]) -> Result<(), String> {
    #[link(name = "bcrypt")]
    unsafe extern "system" {
        fn BCryptGenRandom(
            h_algorithm: *mut core::ffi::c_void,
            pb_buffer: *mut u8,
            cb_buffer: u32,
            dw_flags: u32,
        ) -> i32;
    }
    const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x00000002;
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            buf.as_mut_ptr(),
            buf.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status == 0 {
        Ok(())
    } else {
        Err(format!(
            "OS cryptographic RNG failed (NTSTATUS 0x{status:08X})"
        ))
    }
}

#[cfg(not(windows))]
fn fill_crypto_random(buf: &mut [u8]) -> Result<(), String> {
    let mut file = fs::File::open("/dev/urandom")
        .map_err(|e| format!("Failed to open /dev/urandom: {e}"))?;
    file.read_exact(buf)
        .map_err(|e| format!("Failed reading cryptographic random bytes: {e}"))
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                out.push('%');
                out.push(hex_upper(b >> 4));
                out.push(hex_upper(b & 0x0F));
            }
        }
    }
    out
}

fn hex_upper(nibble: u8) -> char {
    match nibble {
        0..=9 => (b'0' + nibble) as char,
        10..=15 => (b'A' + (nibble - 10)) as char,
        _ => '0',
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (from_hex(bytes[i + 1]), from_hex(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                } else {
                    out.push(bytes[i]);
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn from_hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn parse_query_params(target: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Some((_, query)) = target.split_once('?') else {
        return map;
    };
    let query = query.split('#').next().unwrap_or(query);
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        map.insert(percent_decode(k), percent_decode(v));
    }
    map
}

fn build_form_urlencoded(params: &[(&str, &str)]) -> String {
    params
        .iter()
        .map(|(k, v)| format!("{}={}", percent_encode(k), percent_encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn build_auth_url(
    client_id: &str,
    redirect_uri: &str,
    code_challenge: &str,
    state: &str,
) -> String {
    let params = [
        ("client_id", client_id),
        ("redirect_uri", redirect_uri),
        ("response_type", "code"),
        ("scope", GOOGLE_DRIVE_SCOPE),
        ("access_type", "offline"),
        ("prompt", "consent"),
        ("code_challenge", code_challenge),
        ("code_challenge_method", "S256"),
        ("state", state),
    ];
    let query = build_form_urlencoded(&params);
    format!("{GOOGLE_AUTH_ENDPOINT}?{query}")
}

fn build_html_response(status_line: &str, heading: &str, body_text: &str) -> String {
    let html = format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>CineVault Google Drive</title>\
         <style>body{{margin:0;min-height:100vh;display:flex;align-items:center;justify-content:center;\
         background:#0b0f17;color:#f1f5f9;font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif;}}\
         .card{{background:#131a26;border:1px solid #263244;border-radius:14px;padding:32px 36px;max-width:460px;text-align:center;}}\
         h1{{margin:0 0 12px;font-size:20px;}}p{{margin:0;color:#94a3b8;font-size:15px;line-height:1.5;}}</style>\
         </head><body><div class=\"card\"><h1>{heading}</h1><p>{body_text}</p></div></body></html>"
    );
    format!(
        "HTTP/1.1 {status_line}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        html.len(),
        html
    )
}

async fn await_loopback_oauth_code(
    listener: TcpListener,
    expected_state: &str,
) -> Result<String, String> {
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("Failed configuring OAuth loopback listener: {e}"))?;

    let deadline = Instant::now() + OAUTH_LOOPBACK_TIMEOUT;

    loop {
        if Instant::now() >= deadline {
            return Err("Google OAuth login timed out after 3 minutes.".to_string());
        }

        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                let target = first_line.split_whitespace().nth(1).unwrap_or("/");

                let params = parse_query_params(target);
                if !params.contains_key("code") && !params.contains_key("error") {
                    let _ = stream.write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                    let _ = stream.flush();
                    continue;
                }

                if let Some(oauth_err) = params.get("error") {
                    let msg = format!("Google authorization cancelled or denied ({oauth_err}).");
                    let resp = build_html_response("400 Bad Request", "Authorization Failed", &msg);
                    let _ = stream.write_all(resp.as_bytes());
                    let _ = stream.flush();
                    return Err(msg);
                }

                let state = params.get("state").map(String::as_str).unwrap_or("");
                if state != expected_state {
                    let msg = "OAuth state verification failed. Please retry connecting.".to_string();
                    let resp = build_html_response("400 Bad Request", "Security Check Failed", &msg);
                    let _ = stream.write_all(resp.as_bytes());
                    let _ = stream.flush();
                    return Err(msg);
                }

                let Some(code) = params.get("code").filter(|c| !c.trim().is_empty()) else {
                    let msg = "Authorization callback did not include a code.".to_string();
                    let resp = build_html_response("400 Bad Request", "Missing Code", &msg);
                    let _ = stream.write_all(resp.as_bytes());
                    let _ = stream.flush();
                    return Err(msg);
                };

                let ok_html = build_html_response(
                    "200 OK",
                    "Google Drive Connected",
                    "CineVault connected to Google Drive. You can close this tab.",
                );
                let _ = stream.write_all(ok_html.as_bytes());
                let _ = stream.flush();
                return Ok(code.clone());
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Err(err) => {
                return Err(format!("OAuth loopback listener error: {err}"));
            }
        }
    }
}

/// Run the OAuth 2.0 Desktop Loopback + PKCE flow and persist tokens to `tokens_path`.
pub async fn connect_google_drive(
    client_id: &str,
    client_secret: &str,
    tokens_path: &Path,
) -> Result<GoogleDriveTokens, String> {
    let client_id = client_id.trim();
    let client_secret = client_secret.trim();
    if client_id.is_empty() {
        return Err("Enter your Google OAuth Client ID before connecting.".to_string());
    }

    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|e| format!("Failed to bind local OAuth callback port: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("Failed reading loopback port: {e}"))?
        .port();
    let redirect_uri = format!("http://127.0.0.1:{port}");

    let (code_verifier, code_challenge, state) = generate_pkce_and_state()?;
    let auth_url = build_auth_url(client_id, &redirect_uri, &code_challenge, &state);

    open::that(&auth_url).map_err(|e| format!("Failed to open browser for Google login: {e}"))?;

    let code = await_loopback_oauth_code(listener, &state).await?;

    let http = resilient_client_builder()
        .build()
        .map_err(|e| format!("Failed to build HTTP client: {e}"))?;

    let mut form_params: Vec<(&str, &str)> = vec![
        ("code", &code),
        ("client_id", client_id),
        ("redirect_uri", &redirect_uri),
        ("grant_type", "authorization_code"),
        ("code_verifier", &code_verifier),
    ];
    if !client_secret.is_empty() {
        form_params.push(("client_secret", client_secret));
    }

    let token_resp = http
        .post(GOOGLE_TOKEN_ENDPOINT)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(build_form_urlencoded(&form_params))
        .send()
        .await
        .map_err(|e| format!("Google OAuth token exchange failed: {e}"))?;

    let status = token_resp.status();
    if !status.is_success() {
        let body = token_resp.text().await.unwrap_or_default();
        return Err(format!(
            "Google OAuth token exchange returned HTTP {}: {}",
            status.as_u16(),
            extract_google_error_message(&body)
        ));
    }

    let parsed: OAuthTokenResponse = token_resp
        .json()
        .await
        .map_err(|e| format!("Invalid Google OAuth token response: {e}"))?;

    let now = Utc::now().timestamp();
    let expires_in = parsed.expires_in.max(60);
    let mut tokens = GoogleDriveTokens {
        access_token: parsed.access_token,
        refresh_token: parsed.refresh_token.unwrap_or_default(),
        expires_at_epoch: now + expires_in,
        account_email: String::new(),
        drive_folder_id: String::new(),
        drive_file_id: String::new(),
        last_synced_at: String::new(),
    };

    if let Some(email) = fetch_drive_account_email(&http, &tokens.access_token).await {
        tokens.account_email = email;
    }

    save_tokens(tokens_path, &tokens)?;
    Ok(tokens)
}

async fn fetch_drive_account_email(http: &reqwest::Client, access_token: &str) -> Option<String> {
    let resp = http
        .get(GOOGLE_DRIVE_ABOUT_ENDPOINT)
        .query(&[("fields", "user(emailAddress)")])
        .header(AUTHORIZATION, format!("Bearer {access_token}"))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let parsed: DriveAboutResponse = resp.json().await.ok()?;
    parsed
        .user
        .map(|u| u.email_address.trim().to_string())
        .filter(|s| !s.is_empty())
}

async fn refresh_access_token(
    http: &reqwest::Client,
    client_id: &str,
    client_secret: &str,
    tokens: &mut GoogleDriveTokens,
    tokens_path: &Path,
) -> Result<(), String> {
    let client_id = client_id.trim();
    let client_secret = client_secret.trim();
    if client_id.is_empty() {
        return Err("Google OAuth Client ID is missing in Settings / .env.".to_string());
    }
    if tokens.refresh_token.trim().is_empty() {
        return Err("Google Drive refresh token is missing. Please reconnect Google Drive.".to_string());
    }

    let mut form_params: Vec<(&str, &str)> = vec![
        ("client_id", client_id),
        ("refresh_token", tokens.refresh_token.as_str()),
        ("grant_type", "refresh_token"),
    ];
    if !client_secret.is_empty() {
        form_params.push(("client_secret", client_secret));
    }

    let resp = http
        .post(GOOGLE_TOKEN_ENDPOINT)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(build_form_urlencoded(&form_params))
        .send()
        .await
        .map_err(|e| format!("Google token refresh failed: {e}"))?;

    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(format!(
            "Google token refresh failed (HTTP {}): {}",
            status.as_u16(),
            extract_google_error_message(&body)
        ));
    }

    let parsed: OAuthTokenResponse = resp
        .json()
        .await
        .map_err(|e| format!("Invalid Google refresh response: {e}"))?;

    tokens.access_token = parsed.access_token;
    tokens.expires_at_epoch = Utc::now().timestamp() + parsed.expires_in.max(60);
    if let Some(rt) = parsed.refresh_token.filter(|s| !s.trim().is_empty()) {
        tokens.refresh_token = rt;
    }
    if tokens.account_email.trim().is_empty() {
        if let Some(email) = fetch_drive_account_email(http, &tokens.access_token).await {
            tokens.account_email = email;
        }
    }
    save_tokens(tokens_path, tokens)?;
    Ok(())
}

async fn ensure_valid_access_token(
    http: &reqwest::Client,
    client_id: &str,
    client_secret: &str,
    tokens: &mut GoogleDriveTokens,
    tokens_path: &Path,
) -> Result<(), String> {
    if tokens.is_access_token_expiring(Utc::now().timestamp()) {
        refresh_access_token(http, client_id, client_secret, tokens, tokens_path).await?;
    }
    Ok(())
}

/// Sync `cinevault.db` two-way with `CineVault/cinevault_library.json` on Google Drive.
pub async fn sync_library_with_drive(
    client_id: &str,
    client_secret: &str,
    tokens_path: &Path,
    db_path: &Path,
) -> Result<DriveSyncSummary, String> {
    let mut tokens = load_tokens(tokens_path)?
        .ok_or_else(|| "Google Drive is not connected yet.".to_string())?;

    let http = resilient_client_builder()
        .build()
        .map_err(|e| format!("Failed to build HTTP client: {e}"))?;

    ensure_valid_access_token(&http, client_id, client_secret, &mut tokens, tokens_path).await?;

    let folder_id = match find_or_create_cinevault_folder(&http, &mut tokens).await {
        Ok(id) => id,
        Err(DriveApiErr::Unauthorized) => {
            refresh_access_token(&http, client_id, client_secret, &mut tokens, tokens_path).await?;
            find_or_create_cinevault_folder(&http, &mut tokens)
                .await
                .map_err(|e| e.into_message())?
        }
        Err(e) => return Err(e.into_message()),
    };
    tokens.drive_folder_id = folder_id.clone();

    let maybe_file_id = find_library_file_in_folder(&http, &mut tokens, &folder_id)
        .await
        .map_err(|e| e.into_message())?;

    let (pulled_updates, applied_deletes) = if let Some(file_id) = maybe_file_id {
        tokens.drive_file_id = file_id.clone();
        let remote_json = download_drive_file(&http, &tokens.access_token, &file_id)
            .await
            .map_err(|e| e.into_message())?;

        let db_path_owned: PathBuf = db_path.to_path_buf();
        let (pulled, deleted, merged_json) = tokio::task::spawn_blocking(move || {
            let mut db = Database::open(&db_path_owned)?;
            db.merge_remote_sync(&remote_json)
        })
        .await
        .map_err(|e| format!("Local database sync task failed: {e}"))??;

        upload_update_multipart(&http, &tokens.access_token, &file_id, &merged_json)
            .await
            .map_err(|e| e.into_message())?;

        (pulled, deleted)
    } else {
        let db_path_owned: PathBuf = db_path.to_path_buf();
        let (_, exported_json) = tokio::task::spawn_blocking(move || {
            let db = Database::open(&db_path_owned)?;
            db.export_v2_json_string()
        })
        .await
        .map_err(|e| format!("Local database export task failed: {e}"))??;

        let new_file_id =
            upload_create_multipart(&http, &tokens.access_token, &folder_id, &exported_json)
                .await
                .map_err(|e| e.into_message())?;
        tokens.drive_file_id = new_file_id;
        (0, 0)
    };

    let synced_at = utc_now_iso();
    tokens.last_synced_at = synced_at.clone();
    save_tokens(tokens_path, &tokens)?;

    Ok(DriveSyncSummary {
        pulled_updates,
        applied_deletes,
        synced_at,
        account_email: tokens.account_email,
    })
}

enum DriveApiErr {
    Unauthorized,
    Other(String),
}

impl DriveApiErr {
    fn into_message(self) -> String {
        match self {
            DriveApiErr::Unauthorized => {
                "Google Drive authorization expired. Please reconnect in Settings.".to_string()
            }
            DriveApiErr::Other(msg) => msg,
        }
    }
}

async fn find_or_create_cinevault_folder(
    http: &reqwest::Client,
    tokens: &mut GoogleDriveTokens,
) -> Result<String, DriveApiErr> {
    if !tokens.drive_folder_id.trim().is_empty() {
        let check_url = format!("{GOOGLE_DRIVE_FILES_ENDPOINT}/{}", tokens.drive_folder_id);
        let resp = http
            .get(&check_url)
            .query(&[("fields", "id,trashed")])
            .header(AUTHORIZATION, format!("Bearer {}", tokens.access_token))
            .send()
            .await
            .map_err(|e| DriveApiErr::Other(format!("Drive folder check failed: {e}")))?;

        if resp.status() == StatusCode::UNAUTHORIZED {
            return Err(DriveApiErr::Unauthorized);
        }
        if resp.status().is_success() {
            if let Ok(meta) = resp.json::<DriveFileMetadata>().await {
                if !meta.id.is_empty() && meta.trashed != Some(true) {
                    return Ok(meta.id);
                }
            }
        }
        tokens.drive_folder_id.clear();
    }

    let query = format!(
        "mimeType = 'application/vnd.google-apps.folder' and name = '{DRIVE_FOLDER_NAME}' and trashed = false"
    );
    let list_resp = http
        .get(GOOGLE_DRIVE_FILES_ENDPOINT)
        .query(&[
            ("q", query.as_str()),
            ("spaces", "drive"),
            ("fields", "files(id, name)"),
            ("pageSize", "10"),
        ])
        .header(AUTHORIZATION, format!("Bearer {}", tokens.access_token))
        .send()
        .await
        .map_err(|e| DriveApiErr::Other(format!("Drive folder search failed: {e}")))?;

    if list_resp.status() == StatusCode::UNAUTHORIZED {
        return Err(DriveApiErr::Unauthorized);
    }
    if !list_resp.status().is_success() {
        let body = list_resp.text().await.unwrap_or_default();
        return Err(DriveApiErr::Other(format!(
            "Drive folder search failed: {}",
            extract_google_error_message(&body)
        )));
    }

    let parsed: DriveFilesListResponse = list_resp
        .json()
        .await
        .map_err(|e| DriveApiErr::Other(format!("Invalid Drive folder list response: {e}")))?;
    if let Some(folder) = parsed.files.into_iter().next() {
        return Ok(folder.id);
    }

    let create_body = serde_json::json!({
        "name": DRIVE_FOLDER_NAME,
        "mimeType": "application/vnd.google-apps.folder"
    });
    let create_resp = http
        .post(GOOGLE_DRIVE_FILES_ENDPOINT)
        .header(AUTHORIZATION, format!("Bearer {}", tokens.access_token))
        .json(&create_body)
        .send()
        .await
        .map_err(|e| DriveApiErr::Other(format!("Failed creating CineVault Drive folder: {e}")))?;

    if create_resp.status() == StatusCode::UNAUTHORIZED {
        return Err(DriveApiErr::Unauthorized);
    }
    if !create_resp.status().is_success() {
        let body = create_resp.text().await.unwrap_or_default();
        return Err(DriveApiErr::Other(format!(
            "Failed creating CineVault Drive folder: {}",
            extract_google_error_message(&body)
        )));
    }

    let created: DriveFileMetadata = create_resp
        .json()
        .await
        .map_err(|e| DriveApiErr::Other(format!("Invalid Drive folder create response: {e}")))?;
    Ok(created.id)
}

async fn find_library_file_in_folder(
    http: &reqwest::Client,
    tokens: &mut GoogleDriveTokens,
    folder_id: &str,
) -> Result<Option<String>, DriveApiErr> {
    if !tokens.drive_file_id.trim().is_empty() {
        let check_url = format!("{GOOGLE_DRIVE_FILES_ENDPOINT}/{}", tokens.drive_file_id);
        let resp = http
            .get(&check_url)
            .query(&[("fields", "id,trashed")])
            .header(AUTHORIZATION, format!("Bearer {}", tokens.access_token))
            .send()
            .await
            .map_err(|e| DriveApiErr::Other(format!("Drive file check failed: {e}")))?;

        if resp.status() == StatusCode::UNAUTHORIZED {
            return Err(DriveApiErr::Unauthorized);
        }
        if resp.status().is_success() {
            if let Ok(meta) = resp.json::<DriveFileMetadata>().await {
                if !meta.id.is_empty() && meta.trashed != Some(true) {
                    return Ok(Some(meta.id));
                }
            }
        }
        tokens.drive_file_id.clear();
    }

    let query = format!(
        "name = '{DRIVE_LIBRARY_FILENAME}' and '{folder_id}' in parents and trashed = false"
    );
    let list_resp = http
        .get(GOOGLE_DRIVE_FILES_ENDPOINT)
        .query(&[
            ("q", query.as_str()),
            ("spaces", "drive"),
            ("fields", "files(id, name)"),
            ("pageSize", "10"),
        ])
        .header(AUTHORIZATION, format!("Bearer {}", tokens.access_token))
        .send()
        .await
        .map_err(|e| DriveApiErr::Other(format!("Drive library file search failed: {e}")))?;

    if list_resp.status() == StatusCode::UNAUTHORIZED {
        return Err(DriveApiErr::Unauthorized);
    }
    if !list_resp.status().is_success() {
        let body = list_resp.text().await.unwrap_or_default();
        return Err(DriveApiErr::Other(format!(
            "Drive file search failed: {}",
            extract_google_error_message(&body)
        )));
    }

    let parsed: DriveFilesListResponse = list_resp
        .json()
        .await
        .map_err(|e| DriveApiErr::Other(format!("Invalid Drive file list response: {e}")))?;
    Ok(parsed.files.into_iter().next().map(|f| f.id))
}

async fn download_drive_file(
    http: &reqwest::Client,
    access_token: &str,
    file_id: &str,
) -> Result<String, DriveApiErr> {
    let url = format!("{GOOGLE_DRIVE_FILES_ENDPOINT}/{file_id}");
    let resp = http
        .get(&url)
        .query(&[("alt", "media")])
        .header(AUTHORIZATION, format!("Bearer {access_token}"))
        .send()
        .await
        .map_err(|e| DriveApiErr::Other(format!("Failed downloading Drive library JSON: {e}")))?;

    if resp.status() == StatusCode::UNAUTHORIZED {
        return Err(DriveApiErr::Unauthorized);
    }
    if !resp.status().is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(DriveApiErr::Other(format!(
            "Failed downloading Drive library JSON: {}",
            extract_google_error_message(&body)
        )));
    }

    resp.text()
        .await
        .map_err(|e| DriveApiErr::Other(format!("Failed reading Drive library body: {e}")))
}

async fn upload_create_multipart(
    http: &reqwest::Client,
    access_token: &str,
    folder_id: &str,
    json_payload: &str,
) -> Result<String, DriveApiErr> {
    let metadata = serde_json::json!({
        "name": DRIVE_LIBRARY_FILENAME,
        "mimeType": "application/json",
        "parents": [folder_id]
    })
    .to_string();

    let boundary = make_multipart_boundary()?;
    let body = build_multipart_related_body(&metadata, json_payload, &boundary);

    let resp = http
        .post(GOOGLE_DRIVE_UPLOAD_ENDPOINT)
        .query(&[("uploadType", "multipart"), ("fields", "id")])
        .header(AUTHORIZATION, format!("Bearer {access_token}"))
        .header(
            CONTENT_TYPE,
            format!("multipart/related; boundary={boundary}"),
        )
        .body(body)
        .send()
        .await
        .map_err(|e| DriveApiErr::Other(format!("Failed uploading new Drive file: {e}")))?;

    if resp.status() == StatusCode::UNAUTHORIZED {
        return Err(DriveApiErr::Unauthorized);
    }
    if !resp.status().is_success() {
        let err_body = resp.text().await.unwrap_or_default();
        return Err(DriveApiErr::Other(format!(
            "Failed creating Drive file: {}",
            extract_google_error_message(&err_body)
        )));
    }

    let created: DriveFileMetadata = resp
        .json()
        .await
        .map_err(|e| DriveApiErr::Other(format!("Invalid Drive upload response: {e}")))?;
    Ok(created.id)
}

async fn upload_update_multipart(
    http: &reqwest::Client,
    access_token: &str,
    file_id: &str,
    json_payload: &str,
) -> Result<(), DriveApiErr> {
    let metadata = serde_json::json!({
        "name": DRIVE_LIBRARY_FILENAME,
        "mimeType": "application/json"
    })
    .to_string();

    let boundary = make_multipart_boundary()?;
    let body = build_multipart_related_body(&metadata, json_payload, &boundary);
    let url = format!("{GOOGLE_DRIVE_UPLOAD_ENDPOINT}/{file_id}");

    let resp = http
        .patch(&url)
        .query(&[("uploadType", "multipart"), ("fields", "id")])
        .header(AUTHORIZATION, format!("Bearer {access_token}"))
        .header(
            CONTENT_TYPE,
            format!("multipart/related; boundary={boundary}"),
        )
        .body(body)
        .send()
        .await
        .map_err(|e| DriveApiErr::Other(format!("Failed updating Drive file: {e}")))?;

    if resp.status() == StatusCode::UNAUTHORIZED {
        return Err(DriveApiErr::Unauthorized);
    }
    if !resp.status().is_success() {
        let err_body = resp.text().await.unwrap_or_default();
        return Err(DriveApiErr::Other(format!(
            "Failed updating Drive file: {}",
            extract_google_error_message(&err_body)
        )));
    }

    Ok(())
}

fn make_multipart_boundary() -> Result<String, DriveApiErr> {
    let mut bytes = [0u8; 16];
    fill_crypto_random(&mut bytes).map_err(DriveApiErr::Other)?;
    Ok(format!(
        "cinevault_boundary_{}",
        base64url_encode_nopad(&bytes)
    ))
}

fn build_multipart_related_body(metadata_json: &str, media_json: &str, boundary: &str) -> Vec<u8> {
    let mut body = Vec::with_capacity(metadata_json.len() + media_json.len() + 256);
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(b"Content-Type: application/json; charset=UTF-8\r\n\r\n");
    body.extend_from_slice(metadata_json.as_bytes());
    body.extend_from_slice(format!("\r\n--{boundary}\r\n").as_bytes());
    body.extend_from_slice(b"Content-Type: application/json; charset=UTF-8\r\n\r\n");
    body.extend_from_slice(media_json.as_bytes());
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

fn extract_google_error_message(raw_body: &str) -> String {
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(raw_body) {
        if let Some(desc) = val.get("error_description").and_then(|v| v.as_str()) {
            return desc.to_string();
        }
        if let Some(msg) = val
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(|v| v.as_str())
        {
            return msg.to_string();
        }
        if let Some(err) = val.get("error").and_then(|v| v.as_str()) {
            return err.to_string();
        }
    }
    let trimmed = raw_body.trim();
    if trimmed.is_empty() {
        "Unknown Google API error".to_string()
    } else {
        trimmed.chars().take(200).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_s256_challenge_matches_rfc7636_vector_and_generates_64_char_verifier() {
        // RFC 7636 Appendix B test vector
        let rfc_verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let expected_challenge = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        assert_eq!(
            compute_pkce_s256_challenge(rfc_verifier),
            expected_challenge
        );

        let (verifier, challenge, state) = generate_pkce_and_state().unwrap();
        assert_eq!(verifier.len(), 64);
        assert_eq!(challenge.len(), 43);
        assert!(!state.is_empty());
        assert!(!verifier.contains('='));
        assert!(!verifier.contains('+'));
        assert!(!verifier.contains('/'));
        assert!(!challenge.contains('='));
        assert_eq!(compute_pkce_s256_challenge(&verifier), challenge);
    }

    #[test]
    fn tokens_round_trip_expiry_and_delete() {
        let dir = std::env::temp_dir().join(format!("cinevault_gd_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("google_drive_tokens.json");

        assert!(load_tokens(&path).unwrap().is_none());

        let tokens = GoogleDriveTokens {
            access_token: "ya29.test".to_string(),
            refresh_token: "1//refresh".to_string(),
            expires_at_epoch: 1_800_000_000,
            account_email: "user@example.com".to_string(),
            drive_folder_id: "folder_123".to_string(),
            drive_file_id: "file_456".to_string(),
            last_synced_at: "2026-12-10T09:00:00Z".to_string(),
        };
        assert!(tokens.is_access_token_expiring(1_800_000_000 - 60));
        assert!(!tokens.is_access_token_expiring(1_800_000_000 - 120));

        save_tokens(&path, &tokens).unwrap();
        let loaded = load_tokens(&path).unwrap().unwrap();
        assert_eq!(loaded, tokens);

        delete_tokens(&path).unwrap();
        assert!(!path.exists());
        assert!(load_tokens(&path).unwrap().is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn multipart_related_body_and_auth_url_format_cleanly() {
        let body = String::from_utf8(build_multipart_related_body(
            r#"{"name":"cinevault_library.json"}"#,
            r#"{"version":2}"#,
            "test_boundary",
        ))
        .unwrap();
        assert!(body.contains("--test_boundary\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{\"name\":\"cinevault_library.json\"}"));
        assert!(body.contains("\r\n--test_boundary\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{\"version\":2}\r\n--test_boundary--\r\n"));

        let url = build_auth_url("cid", "http://127.0.0.1:12345", "chal", "st");
        assert!(url.starts_with(GOOGLE_AUTH_ENDPOINT));
        assert!(url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A12345"));
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains("access_type=offline"));
    }
}
