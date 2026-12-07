use crate::models::AppEvent;
use crate::tmdb::install_rustls_provider;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, USER_AGENT};
use reqwest::StatusCode;
use serde::Deserialize;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::Sender;
use std::time::Duration;

const GITHUB_LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/saha-cmd/CineVault/releases/latest";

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
        return Ok(None);
    }

    let version = normalize_version_str(&release.tag_name);
    let release_name = release
        .name
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("CineVault v{version}"));

    Ok(Some(ReleaseInfo {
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
    }))
}

pub async fn download_update(
    info: ReleaseInfo,
    tx: Sender<AppEvent>,
    ctx: egui::Context,
) -> Result<(ReleaseInfo, PathBuf), String> {
    if info.asset_download_url.trim().is_empty() {
        return Err("No downloadable release asset URL was provided.".to_string());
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

    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("Download interrupted: {e}"))?
    {
        file.write_all(&chunk)
            .map_err(|e| format!("Failed writing downloaded update: {e}"))?;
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

    Ok((info, dest_path))
}

pub fn launch_installer_and_exit(
    info: &ReleaseInfo,
    local_path: &Path,
    ctx: &egui::Context,
) -> Result<(), String> {
    if !local_path.exists() {
        return Err(format!(
            "Downloaded installer not found at {}",
            local_path.display()
        ));
    }

    if info.is_msi {
        let mut cmd = Command::new("msiexec.exe");
        cmd.arg("/i").arg(local_path);
        cmd.spawn()
            .map_err(|e| format!("Failed to launch Windows Installer: {e}"))?;
    } else {
        let current_exe = std::env::current_exe()
            .map_err(|e| format!("Failed to resolve current executable path: {e}"))?;
        let updates_dir = local_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| std::env::temp_dir().join("CineVault-Updates"));
        let _ = fs::create_dir_all(&updates_dir);
        let script_path = updates_dir.join("apply_update.cmd");

        let pid = std::process::id();
        let src_str = local_path.to_string_lossy();
        let dst_str = current_exe.to_string_lossy();

        let script = format!(
            "@echo off\r\n\
             setlocal\r\n\
             :wait_loop\r\n\
             tasklist /FI \"PID eq {pid}\" 2>NUL | find /I \"{pid}\" >NUL\r\n\
             if not errorlevel 1 (\r\n\
               timeout /t 1 /nobreak >NUL\r\n\
               goto wait_loop\r\n\
             )\r\n\
             copy /Y \"{src_str}\" \"{dst_str}\" >NUL\r\n\
             if errorlevel 1 (\r\n\
               timeout /t 1 /nobreak >NUL\r\n\
               copy /Y \"{src_str}\" \"{dst_str}\" >NUL\r\n\
             )\r\n\
             start \"\" \"{dst_str}\"\r\n\
             del /F /Q \"{src_str}\" >NUL 2>&1\r\n\
             del /F /Q \"%~f0\" >NUL 2>&1\r\n"
        );

        fs::write(&script_path, script)
            .map_err(|e| format!("Failed to write update helper script: {e}"))?;

        let mut cmd = Command::new("cmd.exe");
        cmd.args(["/C", &script_path.to_string_lossy()]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        cmd.spawn()
            .map_err(|e| format!("Failed to launch portable updater script: {e}"))?;
    }

    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
