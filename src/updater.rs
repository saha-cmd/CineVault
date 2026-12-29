use crate::models::AppEvent;
use crate::tmdb::install_rustls_provider;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, USER_AGENT};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::Duration;

const GITHUB_LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/saha-cmd/CineVault/releases/latest";
const GITHUB_RELEASE_BY_TAG_BASE_URL: &str =
    "https://api.github.com/repos/saha-cmd/CineVault/releases/tags";
pub const UPDATER_STATE_FILENAME: &str = "updater_state.json";
pub const PENDING_WHATS_NEW_FILENAME: &str = "pending_update_whats_new.json";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UpdaterPersistedState {
    #[serde(default)]
    pub last_seen_version: Option<String>,
    #[serde(default)]
    pub skipped_version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PendingWhatsNew {
    pub version: String,
    #[serde(default)]
    pub release_name: String,
    #[serde(default)]
    pub release_notes: String,
    #[serde(default)]
    pub published_at: String,
}

impl PendingWhatsNew {
    pub fn from_release(info: &ReleaseInfo) -> Self {
        Self {
            version: info.version.clone(),
            release_name: info.release_name.clone(),
            release_notes: info.release_notes.clone(),
            published_at: info.published_at.clone(),
        }
    }
}

#[derive(Debug)]
pub enum DownloadOutcome {
    Completed(ReleaseInfo, PathBuf),
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub version: String,
    pub tag_name: String,
    pub release_name: String,
    pub release_notes: String,
    pub published_at: String,
    pub html_url: String,
    pub asset_name: String,
    pub asset_download_url: String,
    pub asset_size_bytes: u64,
    pub is_msi: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateStatus {
    Idle,
    Checking,
    UpToDate,
    Available(ReleaseInfo),
    Downloading {
        info: ReleaseInfo,
        downloaded_bytes: u64,
        total_bytes: u64,
    },
    ReadyToInstall {
        info: ReleaseInfo,
        local_path: PathBuf,
    },
    Error(String),
}

#[derive(Debug, Clone, Deserialize)]
pub struct GitHubAsset {
    pub name: String,
    #[serde(default)]
    pub browser_download_url: String,
    #[serde(default)]
    pub size: u64,
}

#[derive(Debug, Deserialize)]
struct GitHubRelease {
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Returns `true` when running in portable layout (`cinevault.db` or `.env` beside the exe).
pub fn is_portable_mode() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(is_portable_dir))
        .unwrap_or(false)
}

pub fn is_portable_dir(dir: &Path) -> bool {
    dir.join("cinevault.db").exists() || dir.join(".env").exists()
}

pub fn normalize_version_str(raw: &str) -> String {
    let stripped = raw.trim().trim_start_matches(['v', 'V']);
    stripped
        .split(['-', '+'])
        .next()
        .unwrap_or(stripped)
        .trim()
        .to_string()
}

fn parse_semver_triple(raw: &str) -> Option<(u64, u64, u64)> {
    let base = normalize_version_str(raw);
    if base.is_empty() {
        return None;
    }
    let mut parts = base.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = match parts.next() {
        Some(p) => p.parse::<u64>().ok()?,
        None => 0,
    };
    let patch = match parts.next() {
        Some(p) => p.parse::<u64>().ok()?,
        None => 0,
    };
    Some((major, minor, patch))
}

/// Compare semantic versions (`major.minor.patch`), returning `true` strictly when `latest > current`.
pub fn is_newer_version(current: &str, latest_tag: &str) -> bool {
    match (parse_semver_triple(current), parse_semver_triple(latest_tag)) {
        (Some(cur), Some(lat)) => lat > cur,
        _ => false,
    }
}

/// Choose the most appropriate GitHub release asset for Installed (`.msi` first) or Portable (`.exe` first) mode.
pub fn select_best_asset(assets: &[GitHubAsset], is_portable: bool) -> Option<&GitHubAsset> {
    let valid: Vec<&GitHubAsset> = assets
        .iter()
        .filter(|a| !a.browser_download_url.trim().is_empty())
        .collect();

    if valid.is_empty() {
        return None;
    }

    if is_portable {
        valid
            .iter()
            .copied()
            .find(|a| {
                let lower = a.name.to_ascii_lowercase();
                lower.ends_with(".exe") && lower.contains("cinevault")
            })
            .or_else(|| {
                valid
                    .iter()
                    .copied()
                    .find(|a| a.name.to_ascii_lowercase().ends_with(".exe"))
            })
            .or_else(|| {
                valid
                    .iter()
                    .copied()
                    .find(|a| a.name.to_ascii_lowercase().ends_with(".msi"))
            })
    } else {
        valid
            .iter()
            .copied()
            .find(|a| a.name.to_ascii_lowercase().ends_with(".msi"))
            .or_else(|| {
                valid
                    .iter()
                    .copied()
                    .find(|a| a.name.to_ascii_lowercase().ends_with(".exe"))
            })
    }
}

pub fn updater_state_path(data_dir: &Path) -> PathBuf {
    data_dir.join(UPDATER_STATE_FILENAME)
}

pub fn pending_whats_new_path(data_dir: &Path) -> PathBuf {
    data_dir.join(PENDING_WHATS_NEW_FILENAME)
}

pub fn load_updater_state(data_dir: &Path) -> UpdaterPersistedState {
    let path = updater_state_path(data_dir);
    let Ok(raw) = fs::read_to_string(path) else {
        return UpdaterPersistedState::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

pub fn save_updater_state(data_dir: &Path, state: &UpdaterPersistedState) -> Result<(), String> {
    fs::create_dir_all(data_dir)
        .map_err(|e| format!("Failed to create updater state directory: {e}"))?;
    let json = serde_json::to_string_pretty(state)
        .map_err(|e| format!("Failed to serialize updater state: {e}"))?;
    fs::write(updater_state_path(data_dir), json)
        .map_err(|e| format!("Failed to save updater state: {e}"))
}

pub fn save_pending_whats_new(data_dir: &Path, info: &PendingWhatsNew) -> Result<(), String> {
    fs::create_dir_all(data_dir)
        .map_err(|e| format!("Failed to create pending what's new directory: {e}"))?;
    let json = serde_json::to_string_pretty(info)
        .map_err(|e| format!("Failed to serialize pending what's new: {e}"))?;
    fs::write(pending_whats_new_path(data_dir), json)
        .map_err(|e| format!("Failed to save pending what's new: {e}"))
}

pub fn load_pending_whats_new(data_dir: &Path) -> Option<PendingWhatsNew> {
    let path = pending_whats_new_path(data_dir);
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

pub fn clear_pending_whats_new(data_dir: &Path) {
    let path = pending_whats_new_path(data_dir);
    if path.exists() {
        let _ = fs::remove_file(path);
    }
}

fn build_github_client(timeout: Duration) -> Result<reqwest::Client, String> {
    install_rustls_provider();
    let mut headers = HeaderMap::new();
    let ua = format!("CineVault/{}", current_version());
    headers.insert(
        USER_AGENT,
        HeaderValue::from_str(&ua).unwrap_or_else(|_| HeaderValue::from_static("CineVault")),
    );
    headers.insert(
        ACCEPT,
        HeaderValue::from_static("application/vnd.github+json"),
    );

    reqwest::Client::builder()
        .default_headers(headers)
        .timeout(timeout)
        .build()
        .map_err(|e| format!("Failed to initialize updater HTTP client: {e}"))
}

fn release_info_from_github(release: GitHubRelease, is_portable: bool) -> Option<ReleaseInfo> {
    let selected = select_best_asset(&release.assets, is_portable);
    let (asset_name, asset_download_url, asset_size_bytes, is_msi) = match selected {
        Some(asset) => (
            asset.name.clone(),
            asset.browser_download_url.clone(),
            asset.size,
            asset.name.to_ascii_lowercase().ends_with(".msi"),
        ),
        None => (String::new(), String::new(), 0, false),
    };

    if asset_download_url.is_empty() && release.html_url.trim().is_empty() {
        return None;
    }

    let version = normalize_version_str(&release.tag_name);
    let release_name = release
        .name
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("CineVault v{version}"));

    Some(ReleaseInfo {
        version,
        tag_name: release.tag_name,
        release_name,
        release_notes: release.body.unwrap_or_default(),
        published_at: release.published_at.unwrap_or_default(),
        html_url: release.html_url,
        asset_name,
        asset_download_url,
        asset_size_bytes,
        is_msi,
    })
}

pub async fn check_for_updates(is_portable: bool) -> Result<Option<ReleaseInfo>, String> {
    let client = build_github_client(Duration::from_secs(15))?;
    let resp = client
        .get(GITHUB_LATEST_RELEASE_URL)
        .send()
        .await
        .map_err(|e| format!("Network error checking for updates: {e}"))?;

    if resp.status() == StatusCode::NOT_FOUND {
        return Ok(None);
    }

    let status = resp.status();
    if !status.is_success() {
        return Err(format!("GitHub Releases returned HTTP {status}"));
    }

    let release: GitHubRelease = resp
        .json()
        .await
        .map_err(|e| format!("Failed to parse GitHub release response: {e}"))?;

    if release.draft || release.prerelease {
        return Ok(None);
    }

    if !is_newer_version(current_version(), &release.tag_name) {
        return Ok(None);
    }

    Ok(release_info_from_github(release, is_portable))
}

pub async fn fetch_release_by_tag(version: &str) -> Result<Option<ReleaseInfo>, String> {
    let normalized = normalize_version_str(version);
    if normalized.is_empty() {
        return Ok(None);
    }
    let url = format!("{GITHUB_RELEASE_BY_TAG_BASE_URL}/v{normalized}");
    let client = build_github_client(Duration::from_secs(15))?;
    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("Network error fetching release notes: {e}"))?;

    if resp.status() == StatusCode::NOT_FOUND {
        return Ok(None);
    }

    let status = resp.status();
    if !status.is_success() {
        return Err(format!("GitHub Releases returned HTTP {status}"));
    }

    let release: GitHubRelease = resp
        .json()
        .await
        .map_err(|e| format!("Failed to parse GitHub release response: {e}"))?;

    if release.draft {
        return Ok(None);
    }

    Ok(release_info_from_github(release, is_portable_mode()))
}

pub async fn download_update(
    info: ReleaseInfo,
    tx: Sender<AppEvent>,
    ctx: egui::Context,
    cancel_flag: Arc<AtomicBool>,
) -> Result<DownloadOutcome, String> {
    if info.asset_download_url.trim().is_empty() {
        return Err("No downloadable release asset URL was provided.".to_string());
    }

    if cancel_flag.load(Ordering::Relaxed) {
        return Ok(DownloadOutcome::Cancelled);
    }

    let safe_name = Path::new(&info.asset_name)
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(if info.is_msi {
            "CineVault-update.msi"
        } else {
            "cinevault-update.exe"
        })
        .to_string();

    let updates_dir = std::env::temp_dir().join("CineVault-Updates");
    fs::create_dir_all(&updates_dir)
        .map_err(|e| format!("Failed to create updates temp folder: {e}"))?;

    let dest_path = updates_dir.join(&safe_name);
    let part_path = updates_dir.join(format!("{safe_name}.part"));

    let client = build_github_client(Duration::from_secs(300))?;
    let mut resp = client
        .get(&info.asset_download_url)
        .send()
        .await
        .map_err(|e| format!("Failed to start update download: {e}"))?;

    if cancel_flag.load(Ordering::Relaxed) {
        return Ok(DownloadOutcome::Cancelled);
    }

    if !resp.status().is_success() {
        return Err(format!(
            "Update download failed with HTTP {}",
            resp.status()
        ));
    }

    let total_bytes = resp.content_length().unwrap_or(info.asset_size_bytes);

    let mut file = fs::File::create(&part_path)
        .map_err(|e| format!("Failed to create temp download file: {e}"))?;

    let mut downloaded_bytes: u64 = 0;
    let mut last_notified: u64 = 0;
    const NOTIFY_STEP: u64 = 128 * 1024;

    loop {
        if cancel_flag.load(Ordering::Relaxed) {
            drop(file);
            let _ = fs::remove_file(&part_path);
            return Ok(DownloadOutcome::Cancelled);
        }

        let chunk_opt = match resp.chunk().await {
            Ok(opt) => opt,
            Err(e) => {
                drop(file);
                let _ = fs::remove_file(&part_path);
                if cancel_flag.load(Ordering::Relaxed) {
                    return Ok(DownloadOutcome::Cancelled);
                }
                return Err(format!("Download interrupted: {e}"));
            }
        };

        let Some(chunk) = chunk_opt else {
            break;
        };

        if cancel_flag.load(Ordering::Relaxed) {
            drop(file);
            let _ = fs::remove_file(&part_path);
            return Ok(DownloadOutcome::Cancelled);
        }

        if let Err(e) = file.write_all(&chunk) {
            drop(file);
            let _ = fs::remove_file(&part_path);
            return Err(format!("Failed writing downloaded update: {e}"));
        }

        downloaded_bytes += chunk.len() as u64;

        if downloaded_bytes.saturating_sub(last_notified) >= NOTIFY_STEP {
            last_notified = downloaded_bytes;
            let _ = tx.send(AppEvent::UpdateDownloadProgress {
                downloaded_bytes,
                total_bytes,
            });
            ctx.request_repaint();
        }
    }

    file.flush()
        .map_err(|e| format!("Failed to flush downloaded update: {e}"))?;
    drop(file);

    if cancel_flag.load(Ordering::Relaxed) {
        let _ = fs::remove_file(&part_path);
        return Ok(DownloadOutcome::Cancelled);
    }

    if dest_path.exists() {
        let _ = fs::remove_file(&dest_path);
    }
    fs::rename(&part_path, &dest_path)
        .map_err(|e| format!("Failed to finalize downloaded update file: {e}"))?;

    let _ = tx.send(AppEvent::UpdateDownloadProgress {
        downloaded_bytes,
        total_bytes: total_bytes.max(downloaded_bytes),
    });
    ctx.request_repaint();

    Ok(DownloadOutcome::Completed(info, dest_path))
}

fn ps_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

pub fn build_apply_update_ps1(
    old_pid: u32,
    is_msi: bool,
    downloaded_path: &Path,
    old_exe_path: &Path,
    pending_whats_new_file: &Path,
) -> String {
    let dl_q = ps_single_quote(&downloaded_path.to_string_lossy());
    let old_exe_q = ps_single_quote(&old_exe_path.to_string_lossy());
    let pending_q = ps_single_quote(&pending_whats_new_file.to_string_lossy());

    let wait_block = format!(
        "$oldPid = {old_pid}\r\n\
         $oldExePath = {old_exe_q}\r\n\
         $pendingWhatsNewPath = {pending_q}\r\n\
         for ($w = 0; $w -lt 150; $w++) {{\r\n\
             if (-not (Get-Process -Id $oldPid -ErrorAction SilentlyContinue)) {{ break }}\r\n\
             Start-Sleep -Milliseconds 200\r\n\
         }}\r\n"
    );

    if is_msi {
        format!(
            "{wait_block}\
             $msiPath = {dl_q}\r\n\
             $proc = Start-Process -FilePath \"msiexec.exe\" -ArgumentList @(\"/i\", \"`\"$msiPath`\"\", \"/passive\", \"/norestart\") -Wait -PassThru\r\n\
             if ($proc.ExitCode -eq 0 -or $proc.ExitCode -eq 3010) {{\r\n\
                 Start-Sleep -Milliseconds 500\r\n\
                 $candidates = @($oldExePath)\r\n\
                 if ($env:ProgramFiles) {{ $candidates += (Join-Path $env:ProgramFiles \"CineVault\\cinevault.exe\") }}\r\n\
                 if (${{env:ProgramFiles(x86)}}) {{ $candidates += (Join-Path ${{env:ProgramFiles(x86)}} \"CineVault\\cinevault.exe\") }}\r\n\
                 if ($env:LOCALAPPDATA) {{\r\n\
                     $candidates += (Join-Path $env:LOCALAPPDATA \"Programs\\CineVault\\cinevault.exe\")\r\n\
                     $candidates += (Join-Path $env:LOCALAPPDATA \"CineVault\\cinevault.exe\")\r\n\
                 }}\r\n\
                 $targetExe = $candidates | Where-Object {{ $_ -and (Test-Path -LiteralPath $_) }} | Select-Object -First 1\r\n\
                 if ($targetExe) {{\r\n\
                     Start-Process -FilePath $targetExe -WorkingDirectory (Split-Path -Parent $targetExe)\r\n\
                 }}\r\n\
                 Remove-Item -LiteralPath $msiPath -Force -ErrorAction SilentlyContinue\r\n\
             }} else {{\r\n\
                 Remove-Item -LiteralPath $pendingWhatsNewPath -Force -ErrorAction SilentlyContinue\r\n\
                 if ($oldExePath -and (Test-Path -LiteralPath $oldExePath)) {{\r\n\
                     Start-Process -FilePath $oldExePath -WorkingDirectory (Split-Path -Parent $oldExePath)\r\n\
                 }}\r\n\
             }}\r\n\
             Remove-Item -LiteralPath $PSCommandPath -Force -ErrorAction SilentlyContinue\r\n"
        )
    } else {
        format!(
            "{wait_block}\
             $downloadedExe = {dl_q}\r\n\
             $copied = $false\r\n\
             for ($i = 0; $i -lt 10; $i++) {{\r\n\
                 try {{\r\n\
                     Copy-Item -LiteralPath $downloadedExe -Destination $oldExePath -Force -ErrorAction Stop\r\n\
                     $copied = $true\r\n\
                     break\r\n\
                 }} catch {{\r\n\
                     Start-Sleep -Milliseconds 300\r\n\
                 }}\r\n\
             }}\r\n\
             if (-not $copied) {{\r\n\
                 Remove-Item -LiteralPath $pendingWhatsNewPath -Force -ErrorAction SilentlyContinue\r\n\
             }}\r\n\
             if ($oldExePath -and (Test-Path -LiteralPath $oldExePath)) {{\r\n\
                 Start-Process -FilePath $oldExePath -WorkingDirectory (Split-Path -Parent $oldExePath)\r\n\
             }}\r\n\
             Remove-Item -LiteralPath $downloadedExe -Force -ErrorAction SilentlyContinue\r\n\
             Remove-Item -LiteralPath $PSCommandPath -Force -ErrorAction SilentlyContinue\r\n"
        )
    }
}

pub fn launch_installer_and_exit(
    info: &ReleaseInfo,
    local_path: &Path,
    data_dir: &Path,
    ctx: &egui::Context,
) -> Result<(), String> {
    if !local_path.exists() {
        return Err(format!(
            "Downloaded installer not found at {}",
            local_path.display()
        ));
    }

    let current_exe = std::env::current_exe()
        .map_err(|e| format!("Failed to resolve current executable path: {e}"))?;

    let pending = PendingWhatsNew::from_release(info);
    save_pending_whats_new(data_dir, &pending)?;

    let updates_dir = std::env::temp_dir().join("CineVault-Updates");
    if let Err(e) = fs::create_dir_all(&updates_dir) {
        clear_pending_whats_new(data_dir);
        return Err(format!("Failed to create updates temp folder: {e}"));
    }

    let script_path = updates_dir.join("apply_update.ps1");
    let script = build_apply_update_ps1(
        std::process::id(),
        info.is_msi,
        local_path,
        &current_exe,
        &pending_whats_new_path(data_dir),
    );

    if let Err(e) = fs::write(&script_path, script) {
        clear_pending_whats_new(data_dir);
        return Err(format!("Failed to write update helper script: {e}"));
    }

    let mut cmd = Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-WindowStyle",
        "Hidden",
        "-ExecutionPolicy",
        "Bypass",
        "-File",
        &script_path.to_string_lossy(),
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    if let Err(e) = cmd.spawn() {
        clear_pending_whats_new(data_dir);
        return Err(format!("Failed to launch update helper: {e}"));
    }

    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_updater_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "cinevault_updater_test_{}_{}",
            name,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn semver_comparison_detects_strictly_newer_versions() {
        assert!(is_newer_version("0.1.0", "v0.1.1"));
        assert!(is_newer_version("0.1.0", "v0.2.0"));
        assert!(is_newer_version("0.1.0", "V1.0.0"));
        assert!(is_newer_version("0.1.0", "v0.1.1-rc.1"));

        assert!(!is_newer_version("0.1.0", "v0.1.0"));
        assert!(!is_newer_version("0.1.0", "0.1.0"));
        assert!(!is_newer_version("0.1.0", "v0.0.9"));
        assert!(!is_newer_version("0.1.0", "invalid-tag"));
    }

    #[test]
    fn select_best_asset_prefers_msi_for_installed_and_exe_for_portable() {
        let assets = vec![
            GitHubAsset {
                name: "cinevault-portable.exe".to_string(),
                browser_download_url: "https://example.com/cinevault-portable.exe".to_string(),
                size: 17_000_000,
            },
            GitHubAsset {
                name: "CineVault-0.2.0-x64.msi".to_string(),
                browser_download_url: "https://example.com/CineVault-0.2.0-x64.msi".to_string(),
                size: 7_000_000,
            },
        ];

        let installed = select_best_asset(&assets, false).unwrap();
        assert_eq!(installed.name, "CineVault-0.2.0-x64.msi");

        let portable = select_best_asset(&assets, true).unwrap();
        assert_eq!(portable.name, "cinevault-portable.exe");
    }

    #[test]
    fn select_best_asset_falls_back_gracefully_when_only_one_format_exists() {
        let msi_only = vec![GitHubAsset {
            name: "CineVault-0.2.0-x64.msi".to_string(),
            browser_download_url: "https://example.com/CineVault-0.2.0-x64.msi".to_string(),
            size: 7_000_000,
        }];
        assert_eq!(
            select_best_asset(&msi_only, true).unwrap().name,
            "CineVault-0.2.0-x64.msi"
        );

        let exe_only = vec![GitHubAsset {
            name: "cinevault.exe".to_string(),
            browser_download_url: "https://example.com/cinevault.exe".to_string(),
            size: 17_000_000,
        }];
        assert_eq!(
            select_best_asset(&exe_only, false).unwrap().name,
            "cinevault.exe"
        );
    }

    #[test]
    fn updater_state_and_pending_whats_new_round_trip() {
        let dir = temp_updater_dir("state_roundtrip");

        assert_eq!(load_updater_state(&dir), UpdaterPersistedState::default());
        assert_eq!(load_pending_whats_new(&dir), None);

        let state = UpdaterPersistedState {
            last_seen_version: Some("0.1.20".to_string()),
            skipped_version: Some("0.1.21".to_string()),
        };
        save_updater_state(&dir, &state).unwrap();
        assert_eq!(load_updater_state(&dir), state);

        let pending = PendingWhatsNew {
            version: "0.1.21".to_string(),
            release_name: "CineVault v0.1.21 — Seamless Updates".to_string(),
            release_notes: "## Highlights\n- Zero-click updates".to_string(),
            published_at: "2026-12-29T00:00:00Z".to_string(),
        };
        save_pending_whats_new(&dir, &pending).unwrap();
        assert_eq!(load_pending_whats_new(&dir), Some(pending));

        clear_pending_whats_new(&dir);
        assert_eq!(load_pending_whats_new(&dir), None);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_update_ps1_msi_uses_passive_norestart_waits_pid_relaunches_and_cleans_pending() {
        let script = build_apply_update_ps1(
            4242,
            true,
            Path::new(r"C:\Temp\CineVault-Updates\CineVault-0.1.21-x64.msi"),
            Path::new(r"C:\Program Files\CineVault\cinevault.exe"),
            Path::new(r"C:\Users\Test\AppData\Local\CineVault\pending_update_whats_new.json"),
        );

        assert!(script.contains("$oldPid = 4242"));
        assert!(script.contains("Get-Process -Id $oldPid -ErrorAction SilentlyContinue"));
        assert!(script.contains("Start-Sleep -Milliseconds 200"));
        assert!(script.contains("msiexec.exe"));
        assert!(script.contains("\"/passive\""));
        assert!(script.contains("\"/norestart\""));
        assert!(script.contains("$proc.ExitCode -eq 0 -or $proc.ExitCode -eq 3010"));
        assert!(script.contains("cinevault.exe"));
        assert!(script.contains("Start-Process -FilePath $targetExe"));
        assert!(script.contains("Remove-Item -LiteralPath $pendingWhatsNewPath"));
    }

    #[test]
    fn apply_update_ps1_portable_retries_copy_and_relaunches() {
        let script = build_apply_update_ps1(
            9876,
            false,
            Path::new(r"C:\Temp\CineVault-Updates\cinevault.exe"),
            Path::new(r"D:\Portable\CineVault\cinevault.exe"),
            Path::new(r"D:\Portable\CineVault\pending_update_whats_new.json"),
        );

        assert!(script.contains("$oldPid = 9876"));
        assert!(script.contains("Copy-Item -LiteralPath $downloadedExe -Destination $oldExePath -Force"));
        assert!(script.contains("for ($i = 0; $i -lt 10; $i++)"));
        assert!(script.contains("Start-Process -FilePath $oldExePath"));
        assert!(script.contains("Remove-Item -LiteralPath $pendingWhatsNewPath"));
        assert!(!script.contains("msiexec.exe"));
    }
}
