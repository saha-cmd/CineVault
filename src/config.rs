use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

pub const PLACEHOLDER_API_KEY: &str = "your_tmdb_api_key_here";
pub const PLACEHOLDER_OMDB_KEY: &str = "your_omdb_api_key_here";
pub const DEFAULT_REGION: &str = "US";

pub const REGIONS: &[(&str, &str)] = &[
    ("US", "United States"),
    ("IN", "India"),
    ("GB", "United Kingdom"),
    ("CA", "Canada"),
    ("AU", "Australia"),
    ("JP", "Japan"),
    ("DE", "Germany"),
    ("FR", "France"),
    ("KR", "South Korea"),
    ("BR", "Brazil"),
    ("SG", "Singapore"),
];

#[derive(Clone)]
pub struct AppConfig {
    pub base_dir: PathBuf,
    pub env_path: PathBuf,
    pub db_path: PathBuf,
    pub image_cache_dir: PathBuf,
    pub tmdb_api_key: String,
    pub omdb_api_key: String,
    pub region: String,
    pub developer_mode: bool,
}

impl fmt::Debug for AppConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let tmdb_state = if self.tmdb_api_key.is_empty() {
            "<empty>"
        } else {
            "<redacted>"
        };
        let omdb_state = if self.omdb_api_key.is_empty() {
            "<empty>"
        } else {
            "<redacted>"
        };
        f.debug_struct("AppConfig")
            .field("base_dir", &self.base_dir)
            .field("env_path", &self.env_path)
            .field("db_path", &self.db_path)
            .field("image_cache_dir", &self.image_cache_dir)
            .field("tmdb_api_key", &tmdb_state)
            .field("omdb_api_key", &omdb_state)
            .field("region", &self.region)
            .field("developer_mode", &self.developer_mode)
            .finish()
    }
}

impl AppConfig {
    /// Load configuration resolving paths relative to the executable, with fallback
    /// to the current working directory during `cargo run`.
    pub fn load() -> Self {
        let base_dir = resolve_base_dir();
        Self::load_from_dir(base_dir)
    }

    pub fn load_from_dir(base_dir: PathBuf) -> Self {
        let env_path = base_dir.join(".env");
        let db_path = base_dir.join("cinevault.db");
        let image_cache_dir = base_dir.join("cache").join("images");

        let mut cfg = Self {
            base_dir,
            env_path,
            db_path,
            image_cache_dir,
            tmdb_api_key: String::new(),
            omdb_api_key: String::new(),
            region: DEFAULT_REGION.to_string(),
            developer_mode: false,
        };
        cfg.reload_env();
        cfg
    }

    #[allow(dead_code)]
    pub fn has_api_key(&self) -> bool {
        !self.tmdb_api_key.trim().is_empty()
    }

    #[allow(dead_code)]
    pub fn has_omdb_key(&self) -> bool {
        !self.omdb_api_key.trim().is_empty()
    }

    #[allow(dead_code)]
    pub fn db_filename(&self) -> String {
        self.db_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("cinevault.db")
            .to_string()
    }

    #[allow(dead_code)]
    pub fn region_label(&self) -> &'static str {
        region_name(&self.region)
    }

    /// Reload `TMDB_API_KEY`, `OMDB_API_KEY`, `TMDB_REGION`, and `DEVELOPER_MODE` from `.env` (ignoring placeholders).
    pub fn reload_env(&mut self) {
        let mut tmdb_key: Option<String> = None;
        let mut omdb_key: Option<String> = None;
        let mut region: Option<String> = None;
        let mut developer_mode: Option<bool> = None;

        if self.env_path.exists() {
            if let Ok(iter) = dotenvy::from_path_iter(&self.env_path) {
                for item in iter.flatten() {
                    match item.0.as_str() {
                        "TMDB_API_KEY" => tmdb_key = normalize_api_key(&item.1),
                        "OMDB_API_KEY" => omdb_key = normalize_api_key(&item.1),
                        "TMDB_REGION" => region = normalize_region(&item.1),
                        "DEVELOPER_MODE" => developer_mode = Some(parse_developer_mode(&item.1)),
                        _ => {}
                    }
                }
            }
        }

        if tmdb_key.is_none() {
            if let Ok(val) = std::env::var("TMDB_API_KEY") {
                tmdb_key = normalize_api_key(&val);
            }
        }

        if omdb_key.is_none() {
            if let Ok(val) = std::env::var("OMDB_API_KEY") {
                omdb_key = normalize_api_key(&val);
            }
        }

        if region.is_none() {
            if let Ok(val) = std::env::var("TMDB_REGION") {
                region = normalize_region(&val);
            }
        }

        if developer_mode.is_none() {
            if let Ok(val) = std::env::var("DEVELOPER_MODE") {
                developer_mode = Some(parse_developer_mode(&val));
            }
        }

        self.tmdb_api_key = tmdb_key.unwrap_or_default();
        self.omdb_api_key = omdb_key.unwrap_or_default();
        self.region = region.unwrap_or_else(|| DEFAULT_REGION.to_string());
        self.developer_mode = developer_mode.unwrap_or(false);
    }

    /// Update `TMDB_API_KEY`, `OMDB_API_KEY`, `TMDB_REGION`, and `DEVELOPER_MODE` in `.env` without corrupting other lines.
    pub fn save_settings(
        &mut self,
        new_tmdb_key: &str,
        new_omdb_key: &str,
        new_region: &str,
        developer_mode: bool,
    ) -> Result<(), String> {
        let cleaned_tmdb = sanitize_env_value(new_tmdb_key);
        let cleaned_tmdb = normalize_api_key(&cleaned_tmdb).unwrap_or_default();
        let cleaned_omdb = sanitize_env_value(new_omdb_key);
        let cleaned_omdb = normalize_api_key(&cleaned_omdb).unwrap_or_default();
        let cleaned_region =
            normalize_region(new_region).unwrap_or_else(|| DEFAULT_REGION.to_string());

        update_env_file(
            &self.env_path,
            &cleaned_tmdb,
            &cleaned_omdb,
            &cleaned_region,
            developer_mode,
        )?;

        self.tmdb_api_key = cleaned_tmdb;
        self.omdb_api_key = cleaned_omdb;
        self.region = cleaned_region;
        self.developer_mode = developer_mode;
        Ok(())
    }
}

pub fn parse_developer_mode(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

pub fn normalize_api_key(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case(PLACEHOLDER_API_KEY)
        || trimmed.eq_ignore_ascii_case(PLACEHOLDER_OMDB_KEY)
    {
        None
    } else {
        Some(trimmed.to_string())
    }
}

pub fn normalize_region(raw: &str) -> Option<String> {
    let upper = raw.trim().to_ascii_uppercase();
    if REGIONS.iter().any(|(code, _)| *code == upper) {
        Some(upper)
    } else {
        None
    }
}

#[allow(dead_code)]
pub fn region_name(code: &str) -> &'static str {
    REGIONS
        .iter()
        .find(|(c, _)| *c == code)
        .map(|(_, name)| *name)
        .unwrap_or("United States")
}

fn sanitize_env_value(raw: &str) -> String {
    raw.chars()
        .filter(|c| *c != '\r' && *c != '\n')
        .collect::<String>()
        .trim()
        .to_string()
}

fn update_env_file(
    env_path: &Path,
    tmdb_key: &str,
    omdb_key: &str,
    region: &str,
    developer_mode: bool,
) -> Result<(), String> {
    if let Some(parent) = env_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create config directory: {e}"))?;
    }

    let existing = if env_path.exists() {
        fs::read_to_string(env_path).map_err(|e| format!("Failed to read .env: {e}"))?
    } else {
        String::new()
    };

    let line_ending = if existing.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = if existing.is_empty() {
        Vec::new()
    } else {
        existing
            .lines()
            .map(|l| l.trim_end_matches('\r').to_string())
            .collect()
    };

    let mut found_tmdb = false;
    let mut found_omdb = false;
    let mut found_region = false;
    let mut found_dev_mode = false;
    let dev_val = if developer_mode { "true" } else { "false" };

    for line in &mut lines {
        if let Some((prefix, key_name)) = parse_env_assignment_key(line) {
            if key_name == "TMDB_API_KEY" {
                *line = format!("{prefix}TMDB_API_KEY={tmdb_key}");
                found_tmdb = true;
            } else if key_name == "OMDB_API_KEY" {
                *line = format!("{prefix}OMDB_API_KEY={omdb_key}");
                found_omdb = true;
            } else if key_name == "TMDB_REGION" {
                *line = format!("{prefix}TMDB_REGION={region}");
                found_region = true;
            } else if key_name == "DEVELOPER_MODE" {
                *line = format!("{prefix}DEVELOPER_MODE={dev_val}");
                found_dev_mode = true;
            }
        }
    }

    if !found_tmdb {
        lines.push(format!("TMDB_API_KEY={tmdb_key}"));
    }
    if !found_omdb && !omdb_key.is_empty() {
        lines.push(format!("OMDB_API_KEY={omdb_key}"));
    }
    if !found_region {
        lines.push(format!("TMDB_REGION={region}"));
    }
    if !found_dev_mode {
        lines.push(format!("DEVELOPER_MODE={dev_val}"));
    }

    let mut output = lines.join(line_ending);
    output.push_str(line_ending);

    fs::write(env_path, output).map_err(|e| format!("Failed to write .env: {e}"))
}

fn parse_env_assignment_key(line: &str) -> Option<(&str, &str)> {
    let trimmed_start = line.trim_start();
    if trimmed_start.is_empty() || trimmed_start.starts_with('#') {
        return None;
    }

    let leading_len = line.len() - trimmed_start.len();
    let (prefix_end, after_export) = if let Some(rest) = trimmed_start.strip_prefix("export ") {
        let rest_trimmed = rest.trim_start();
        let consumed = line.len() - rest_trimmed.len();
        (consumed, rest_trimmed)
    } else {
        (leading_len, trimmed_start)
    };

    let eq_idx = after_export.find('=')?;
    let key = after_export[..eq_idx].trim();
    if key.is_empty() {
        return None;
    }
    Some((&line[..prefix_end], key))
}

pub fn resolve_base_dir() -> PathBuf {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let cwd = std::env::current_dir().ok();
    let local_app_data = env_dir("LOCALAPPDATA");
    let app_data = env_dir("APPDATA");

    let resolved = resolve_base_dir_with(
        exe_dir.as_deref(),
        cwd.as_deref(),
        local_app_data.as_deref(),
        app_data.as_deref(),
    );

    if resolved.is_installed {
        prepare_installed_dir(&resolved.path, exe_dir.as_deref());
    }

    resolved.path
}

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ResolvedBaseDir {
    path: PathBuf,
    is_installed: bool,
}

fn resolve_base_dir_with(
    exe_dir: Option<&Path>,
    cwd: Option<&Path>,
    local_app_data: Option<&Path>,
    app_data: Option<&Path>,
) -> ResolvedBaseDir {
    if let Some(exe) = exe_dir {
        // 1. Development (`cargo run` / `cargo test`): Cargo target dir with Cargo.toml ancestor
        if is_cargo_target_dir(exe) {
            if let Some(manifest_dir) = find_cargo_manifest_ancestor(exe) {
                return ResolvedBaseDir {
                    path: cwd.map(Path::to_path_buf).unwrap_or(manifest_dir),
                    is_installed: false,
                };
            }
        }

        // 2. Portable Mode: executable directory already contains cinevault.db or .env
        if exe.join("cinevault.db").exists() || exe.join(".env").exists() {
            return ResolvedBaseDir {
                path: exe.to_path_buf(),
                is_installed: false,
            };
        }
    }

    // 3. Installed `.msi` Mode: default to %LOCALAPPDATA%\CineVault (with %APPDATA% / exe fallback)
    if let Some(local) = local_app_data {
        return ResolvedBaseDir {
            path: local.join("CineVault"),
            is_installed: true,
        };
    }
    if let Some(roaming) = app_data {
        return ResolvedBaseDir {
            path: roaming.join("CineVault"),
            is_installed: true,
        };
    }
    if let Some(exe) = exe_dir {
        return ResolvedBaseDir {
            path: exe.to_path_buf(),
            is_installed: false,
        };
    }

    ResolvedBaseDir {
        path: cwd.map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from(".")),
        is_installed: false,
    }
}

fn prepare_installed_dir(base_dir: &Path, exe_dir: Option<&Path>) {
    let _ = fs::create_dir_all(base_dir);
    let target_env = base_dir.join(".env");
    if !target_env.exists() {
        if let Some(exe) = exe_dir {
            let template = exe.join(".env.example");
            if template.exists() {
                let _ = fs::copy(&template, &target_env);
            }
        }
    }
}

fn find_cargo_manifest_ancestor(dir: &Path) -> Option<PathBuf> {
    let mut cur = Some(dir);
    while let Some(p) = cur {
        if p.join("Cargo.toml").is_file() {
            return Some(p.to_path_buf());
        }
        cur = p.parent();
    }
    None
}

fn is_cargo_target_dir(dir: &Path) -> bool {
    let mut cur = Some(dir);
    let mut saw_profile = false;
    while let Some(p) = cur {
        if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
            if name == "debug" || name == "release" || name == "deps" || name == "examples" {
                saw_profile = true;
            } else if name == "target" && saw_profile {
                return true;
            }
        }
        cur = p.parent();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "cinevault_cfg_test_{}_{}",
            name,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn placeholder_api_key_is_ignored() {
        assert_eq!(normalize_api_key("your_tmdb_api_key_here"), None);
        assert_eq!(normalize_api_key("  YOUR_TMDB_API_KEY_HERE  "), None);
        assert_eq!(normalize_api_key("   "), None);
        assert_eq!(
            normalize_api_key(" abc123 "),
            Some("abc123".to_string())
        );
    }

    #[test]
    fn save_settings_preserves_unrelated_lines_and_comments() {
        let dir = temp_test_dir("preserve");
        let env_path = dir.join(".env");
        fs::write(
            &env_path,
            "# CineVault config\nCUSTOM_FLAG=true\nTMDB_API_KEY=your_tmdb_api_key_here\n# keep comment\nOTHER=hello=world\n",
        )
        .unwrap();

        let mut cfg = AppConfig::load_from_dir(dir.clone());
        assert!(!cfg.has_api_key());
        assert_eq!(cfg.region, "US");
        assert!(!cfg.developer_mode);

        cfg.save_settings("my_test_v3_key", "my_omdb_key", "JP", false)
            .unwrap();

        let written = fs::read_to_string(&env_path).unwrap();
        assert!(written.contains("# CineVault config"));
        assert!(written.contains("CUSTOM_FLAG=true"));
        assert!(written.contains("# keep comment"));
        assert!(written.contains("OTHER=hello=world"));
        assert!(written.contains("TMDB_API_KEY=my_test_v3_key"));
        assert!(written.contains("OMDB_API_KEY=my_omdb_key"));
        assert!(written.contains("TMDB_REGION=JP"));
        assert!(written.contains("DEVELOPER_MODE=false"));

        let reloaded = AppConfig::load_from_dir(dir.clone());
        assert_eq!(reloaded.tmdb_api_key, "my_test_v3_key");
        assert_eq!(reloaded.omdb_api_key, "my_omdb_key");
        assert_eq!(reloaded.region, "JP");
        assert!(!reloaded.developer_mode);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn developer_mode_defaults_false_and_round_trips_preserving_keys() {
        let dir = temp_test_dir("dev_mode_roundtrip");
        let env_path = dir.join(".env");
        fs::write(&env_path, "TMDB_API_KEY=tmdb_secret\nOMDB_API_KEY=omdb_secret\nTMDB_REGION=IN\n")
            .unwrap();

        let mut cfg = AppConfig::load_from_dir(dir.clone());
        assert!(!cfg.developer_mode);
        assert_eq!(cfg.tmdb_api_key, "tmdb_secret");
        assert_eq!(cfg.omdb_api_key, "omdb_secret");
        assert_eq!(cfg.region, "IN");

        // Enable developer_mode and save
        cfg.save_settings(&cfg.tmdb_api_key.clone(), &cfg.omdb_api_key.clone(), &cfg.region.clone(), true)
            .unwrap();
        let reloaded_on = AppConfig::load_from_dir(dir.clone());
        assert!(reloaded_on.developer_mode);
        assert_eq!(reloaded_on.tmdb_api_key, "tmdb_secret");
        assert_eq!(reloaded_on.omdb_api_key, "omdb_secret");

        // Also test DEVELOPER_MODE=1 / yes / on parsing
        for truthy in ["1", "yes", "on"] {
            fs::write(
                &env_path,
                format!("DEVELOPER_MODE={truthy}\nTMDB_API_KEY=tmdb_secret\n"),
            )
            .unwrap();
            let reloaded_truthy = AppConfig::load_from_dir(dir.clone());
            assert!(
                reloaded_truthy.developer_mode,
                "expected DEVELOPER_MODE={truthy} to parse true"
            );
        }

        // Turn developer_mode back OFF -> must preserve keys untouched
        let mut cfg2 = reloaded_on;
        cfg2.save_settings(&cfg2.tmdb_api_key.clone(), &cfg2.omdb_api_key.clone(), &cfg2.region.clone(), false)
            .unwrap();
        let reloaded_off = AppConfig::load_from_dir(dir.clone());
        assert!(!reloaded_off.developer_mode);
        assert_eq!(reloaded_off.tmdb_api_key, "tmdb_secret");
        assert_eq!(reloaded_off.omdb_api_key, "omdb_secret");
        assert_eq!(reloaded_off.region, "IN");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn region_validation_falls_back_to_us() {
        assert_eq!(normalize_region("in"), Some("IN".to_string()));
        assert_eq!(normalize_region("sg"), Some("SG".to_string()));
        assert_eq!(normalize_region("XX"), None);
    }

    #[test]
    fn resolve_base_dir_prefers_portable_over_local_appdata() {
        let root = temp_test_dir("portable_prec");
        let exe_dir = root.join("portable_app");
        let local_app_data = root.join("LocalAppData");
        fs::create_dir_all(&exe_dir).unwrap();
        fs::create_dir_all(&local_app_data).unwrap();
        fs::write(exe_dir.join("cinevault.db"), b"").unwrap();

        let resolved = resolve_base_dir_with(
            Some(&exe_dir),
            Some(&root),
            Some(&local_app_data),
            None,
        );

        assert_eq!(resolved.path, exe_dir);
        assert!(!resolved.is_installed);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn resolve_base_dir_defaults_to_local_appdata_when_installed() {
        let root = temp_test_dir("installed_msi");
        let exe_dir = root.join("ProgramFiles").join("CineVault");
        let local_app_data = root.join("LocalAppData");
        let roaming_app_data = root.join("RoamingAppData");
        fs::create_dir_all(&exe_dir).unwrap();
        fs::write(exe_dir.join(".env.example"), "TMDB_API_KEY=your_tmdb_api_key_here\n").unwrap();

        let resolved = resolve_base_dir_with(
            Some(&exe_dir),
            Some(&exe_dir),
            Some(&local_app_data),
            Some(&roaming_app_data),
        );

        assert_eq!(resolved.path, local_app_data.join("CineVault"));
        assert!(resolved.is_installed);

        prepare_installed_dir(&resolved.path, Some(&exe_dir));
        assert!(resolved.path.is_dir());
        assert_eq!(
            fs::read_to_string(resolved.path.join(".env")).unwrap(),
            "TMDB_API_KEY=your_tmdb_api_key_here\n"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn resolve_base_dir_uses_cwd_for_cargo_target_with_manifest() {
        let root = temp_test_dir("cargo_dev");
        let target_debug = root.join("target").join("debug");
        let local_app_data = root.join("LocalAppData");
        let work_dir = root.join("custom_cwd");
        fs::create_dir_all(&target_debug).unwrap();
        fs::create_dir_all(&work_dir).unwrap();
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"cinevault\"\n").unwrap();

        let resolved = resolve_base_dir_with(
            Some(&target_debug),
            Some(&work_dir),
            Some(&local_app_data),
            None,
        );

        assert_eq!(resolved.path, work_dir);
        assert!(!resolved.is_installed);

        let _ = fs::remove_dir_all(&root);
    }
}
