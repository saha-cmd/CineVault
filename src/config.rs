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

    /// Reload `TMDB_API_KEY`, `OMDB_API_KEY`, and `TMDB_REGION` from `.env` (ignoring placeholders).
    pub fn reload_env(&mut self) {
        let mut tmdb_key: Option<String> = None;
        let mut omdb_key: Option<String> = None;
        let mut region: Option<String> = None;

        if self.env_path.exists() {
            if let Ok(iter) = dotenvy::from_path_iter(&self.env_path) {
                for item in iter.flatten() {
                    match item.0.as_str() {
                        "TMDB_API_KEY" => tmdb_key = normalize_api_key(&item.1),
                        "OMDB_API_KEY" => omdb_key = normalize_api_key(&item.1),
                        "TMDB_REGION" => region = normalize_region(&item.1),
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

        self.tmdb_api_key = tmdb_key.unwrap_or_default();
        self.omdb_api_key = omdb_key.unwrap_or_default();
        self.region = region.unwrap_or_else(|| DEFAULT_REGION.to_string());
    }

    /// Update `TMDB_API_KEY`, `OMDB_API_KEY`, and `TMDB_REGION` in `.env` without corrupting other lines.
    pub fn save_settings(
        &mut self,
        new_tmdb_key: &str,
        new_omdb_key: &str,
        new_region: &str,
    ) -> Result<(), String> {
        let cleaned_tmdb = sanitize_env_value(new_tmdb_key);
        let cleaned_tmdb = normalize_api_key(&cleaned_tmdb).unwrap_or_default();
        let cleaned_omdb = sanitize_env_value(new_omdb_key);
        let cleaned_omdb = normalize_api_key(&cleaned_omdb).unwrap_or_default();
        let cleaned_region =
            normalize_region(new_region).unwrap_or_else(|| DEFAULT_REGION.to_string());

        update_env_file(&self.env_path, &cleaned_tmdb, &cleaned_omdb, &cleaned_region)?;

        self.tmdb_api_key = cleaned_tmdb;
        self.omdb_api_key = cleaned_omdb;
        self.region = cleaned_region;
        Ok(())
    }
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

fn resolve_base_dir() -> PathBuf {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let cwd = std::env::current_dir().ok();

    if let Some(ref exe) = exe_dir {
        // Standalone / packaged layout: exe sits right beside cinevault.db or .env
        if exe.join("cinevault.db").exists() || exe.join(".env").exists() {
            return exe.clone();
        }
        // Running via `cargo run` or `cargo test`: exe lives under target/{debug,release,...}
        if is_cargo_target_dir(exe) {
            if let Some(ref dir) = cwd {
                return dir.clone();
            }
        }
        return exe.clone();
    }

    cwd.unwrap_or_else(|| PathBuf::from("."))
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

        cfg.save_settings("my_test_v3_key", "my_omdb_key", "JP").unwrap();

        let written = fs::read_to_string(&env_path).unwrap();
        assert!(written.contains("# CineVault config"));
        assert!(written.contains("CUSTOM_FLAG=true"));
        assert!(written.contains("# keep comment"));
        assert!(written.contains("OTHER=hello=world"));
        assert!(written.contains("TMDB_API_KEY=my_test_v3_key"));
        assert!(written.contains("OMDB_API_KEY=my_omdb_key"));
        assert!(written.contains("TMDB_REGION=JP"));

        let reloaded = AppConfig::load_from_dir(dir.clone());
        assert_eq!(reloaded.tmdb_api_key, "my_test_v3_key");
        assert_eq!(reloaded.omdb_api_key, "my_omdb_key");
        assert_eq!(reloaded.region, "JP");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn region_validation_falls_back_to_us() {
        assert_eq!(normalize_region("in"), Some("IN".to_string()));
        assert_eq!(normalize_region("sg"), Some("SG".to_string()));
        assert_eq!(normalize_region("XX"), None);
    }
}
