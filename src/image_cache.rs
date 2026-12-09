use crate::models::{AppEvent, DecodedImage};
use egui::{ColorImage, Context, TextureHandle, TextureId, TextureOptions};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

const TMDB_IMAGE_BASE: &str = "https://image.tmdb.org/t/p";

pub struct ImageCache {
    cache_dir: PathBuf,
    http: reqwest::Client,
    textures: HashMap<String, TextureHandle>,
    in_flight: HashSet<String>,
    failed: HashSet<String>,
}

impl ImageCache {
    pub fn new(cache_dir: PathBuf) -> Result<Self, String> {
        let _ = fs::create_dir_all(&cache_dir);
        let http = crate::media_service::resilient_client_builder()
            .user_agent("CineVault-Rust/0.1")
            .build()
            .map_err(|e| format!("Failed to initialize image HTTP client: {e}"))?;

        Ok(Self {
            cache_dir,
            http,
            textures: HashMap::new(),
            in_flight: HashSet::new(),
            failed: HashSet::new(),
        })
    }

    pub fn get_cached(&self, size: &str, image_path_or_url: &str) -> Option<TextureId> {
        let trimmed = image_path_or_url.trim();
        if trimmed.is_empty() {
            return None;
        }
        let (normalized_path, _) = resolve_image_url(size, trimmed);
        let cache_key = make_cache_key(size, &normalized_path);
        self.textures.get(&cache_key).map(|handle| handle.id())
    }

    pub fn cached_poster_disk_path_and_url(
        &self,
        poster_path_or_url: &str,
    ) -> (Option<PathBuf>, Option<String>) {
        let trimmed = poster_path_or_url.trim();
        if trimmed.is_empty() {
            return (None, None);
        }
        let mut disk_hit = None;
        for size in ["w500", "w342"] {
            let (norm, _) = resolve_image_url(size, trimmed);
            let candidate = disk_cache_path(&self.cache_dir, size, &norm);
            if candidate.is_file() {
                disk_hit = Some(candidate);
                break;
            }
        }
        let (_, fallback_url) = resolve_image_url("w500", trimmed);
        (disk_hit, Some(fallback_url))
    }

    pub fn get_or_request(
        &mut self,
        ctx: &Context,
        size: &str,
        image_path_or_url: &str,
        runtime: &tokio::runtime::Runtime,
        tx: &mpsc::Sender<AppEvent>,
    ) -> Option<TextureId> {
        let trimmed = image_path_or_url.trim();
        if trimmed.is_empty() {
            return None;
        }

        let (normalized_path, url) = resolve_image_url(size, trimmed);
        let cache_key = make_cache_key(size, &normalized_path);

        if let Some(handle) = self.textures.get(&cache_key) {
            return Some(handle.id());
        }

        if self.in_flight.contains(&cache_key) || self.failed.contains(&cache_key) {
            return None;
        }

        self.in_flight.insert(cache_key.clone());

        let disk_path = disk_cache_path(&self.cache_dir, size, &normalized_path);
        let http = self.http.clone();
        let ctx_clone = ctx.clone();
        let tx_clone = tx.clone();

        runtime.spawn(async move {
            let result = load_or_download_image(&http, &disk_path, &url).await;
            let _ = tx_clone.send(AppEvent::ImageReady { cache_key, result });
            ctx_clone.request_repaint();
        });

        None
    }

    pub fn on_image_ready(
        &mut self,
        ctx: &Context,
        cache_key: String,
        result: Result<DecodedImage, String>,
    ) {
        self.in_flight.remove(&cache_key);
        match result {
            Ok(img) => {
                let color_image =
                    ColorImage::from_rgba_unmultiplied([img.width, img.height], &img.rgba);
                let handle =
                    ctx.load_texture(cache_key.clone(), color_image, TextureOptions::LINEAR);
                self.textures.insert(cache_key, handle);
            }
            Err(_) => {
                self.failed.insert(cache_key);
            }
        }
    }

    pub fn disk_stats(&self) -> (usize, u64) {
        collect_dir_stats(&self.cache_dir)
    }

    pub fn clear_disk_cache(&mut self) -> Result<(usize, u64), String> {
        let (count, bytes) = self.disk_stats();
        if self.cache_dir.exists() {
            fs::remove_dir_all(&self.cache_dir)
                .map_err(|e| format!("Failed to clear image cache: {e}"))?;
        }
        fs::create_dir_all(&self.cache_dir)
            .map_err(|e| format!("Failed to recreate image cache directory: {e}"))?;
        self.textures.clear();
        self.failed.clear();
        Ok((count, bytes))
    }
}

pub fn is_remote_url(path: &str) -> bool {
    let trimmed = path.trim();
    trimmed.starts_with("http://") || trimmed.starts_with("https://")
}

/// Rewrites IMDb / Amazon image URLs containing a `_V1_` resize token to `_V1_SX1080.jpg`
/// so widescreen hero banners render crisply.
pub fn resize_amazon_banner_url(url: &str) -> String {
    let trimmed = url.trim();
    let lower = trimmed.to_ascii_lowercase();
    if (lower.starts_with("http://") || lower.starts_with("https://"))
        && lower.contains("m.media-amazon.com")
    {
        if let Some(idx) = trimmed.rfind("_V1_") {
            let tail = &trimmed[idx..];
            let tail_no_query = tail.split(['?', '#']).next().unwrap_or(tail);
            if !tail_no_query.contains('/') {
                if let Some(q_idx) = tail.find(['?', '#']) {
                    return format!("{}_V1_SX1080.jpg{}", &trimmed[..idx], &tail[q_idx..]);
                }
                return format!("{}_V1_SX1080.jpg", &trimmed[..idx]);
            }
        }
    }
    trimmed.to_string()
}

pub fn resolve_image_url(size: &str, image_path_or_url: &str) -> (String, String) {
    let trimmed = image_path_or_url.trim();
    if is_remote_url(trimmed) {
        if matches!(size, "banner" | "w780") {
            let banner_url = resize_amazon_banner_url(trimmed);
            (banner_url.clone(), banner_url)
        } else {
            (trimmed.to_string(), trimmed.to_string())
        }
    } else {
        let normalized_path = if trimmed.starts_with('/') {
            trimmed.to_string()
        } else {
            format!("/{trimmed}")
        };
        let tmdb_size = if size == "banner" { "w780" } else { size };
        let url = format!("{TMDB_IMAGE_BASE}/{tmdb_size}{normalized_path}");
        (normalized_path, url)
    }
}

pub fn make_cache_key(size: &str, path_or_url: &str) -> String {
    format!("{size}:{path_or_url}")
}

pub fn disk_cache_path(base_cache_dir: &Path, size: &str, path_or_url: &str) -> PathBuf {
    let url_key = if is_remote_url(path_or_url) {
        format!("{size}:{path_or_url}")
    } else {
        format!("{size}{path_or_url}")
    };
    let digest = Sha256::digest(url_key.as_bytes());
    let mut short_hash = String::with_capacity(32);
    for byte in digest.iter().take(16) {
        use std::fmt::Write;
        let _ = write!(short_hash, "{byte:02x}");
    }
    let clean_path = path_or_url
        .split(['?', '#'])
        .next()
        .unwrap_or(path_or_url);
    let ext = Path::new(clean_path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .filter(|s| matches!(s.as_str(), "jpg" | "jpeg" | "png" | "webp"))
        .unwrap_or_else(|| "jpg".to_string());

    base_cache_dir
        .join(size)
        .join(format!("{short_hash}.{ext}"))
}

async fn load_or_download_image(
    http: &reqwest::Client,
    disk_path: &Path,
    url: &str,
) -> Result<DecodedImage, String> {
    let bytes = if disk_path.exists() {
        let path_owned = disk_path.to_path_buf();
        tokio::task::spawn_blocking(move || fs::read(&path_owned))
            .await
            .map_err(|e| format!("Disk read task failed: {e}"))?
            .map_err(|e| format!("Failed to read cached image: {e}"))?
    } else {
        let resp = http
            .get(url)
            .send()
            .await
            .map_err(|e| format!("Image request failed: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("Image HTTP {}", resp.status().as_u16()));
        }
        let downloaded = resp
            .bytes()
            .await
            .map_err(|e| format!("Failed reading image bytes: {e}"))?
            .to_vec();

        let write_path = disk_path.to_path_buf();
        let bytes_for_disk = downloaded.clone();
        let _ = tokio::task::spawn_blocking(move || {
            if let Some(parent) = write_path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let tmp_path = write_path.with_extension("tmp");
            if fs::write(&tmp_path, &bytes_for_disk).is_ok() {
                if fs::rename(&tmp_path, &write_path).is_err() {
                    let _ = fs::write(&write_path, &bytes_for_disk);
                    let _ = fs::remove_file(&tmp_path);
                }
            }
        })
        .await;

        downloaded
    };

    tokio::task::spawn_blocking(move || decode_rgba(&bytes))
        .await
        .map_err(|e| format!("Image decode task failed: {e}"))?
}

fn decode_rgba(bytes: &[u8]) -> Result<DecodedImage, String> {
    let img = image::load_from_memory(bytes)
        .map_err(|e| format!("Failed to decode image bytes: {e}"))?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    Ok(DecodedImage {
        width: w as usize,
        height: h as usize,
        rgba: rgba.into_raw(),
    })
}

fn collect_dir_stats(dir: &Path) -> (usize, u64) {
    if !dir.exists() {
        return (0, 0);
    }
    let mut count = 0usize;
    let mut total_bytes = 0u64;
    let Ok(entries) = fs::read_dir(dir) else {
        return (0, 0);
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let (c, b) = collect_dir_stats(&path);
            count += c;
            total_bytes += b;
        } else if let Ok(meta) = entry.metadata() {
            count += 1;
            total_bytes += meta.len();
        }
    }
    (count, total_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_path_uses_size_folder_and_32_hex_sha256() {
        let base = PathBuf::from("cache/images");
        let p = disk_cache_path(&base, "w342", "/abc123.png");
        let normalized = p.to_string_lossy().replace('\\', "/");
        assert!(normalized.starts_with("cache/images/w342/"));
        assert!(normalized.ends_with(".png"));
        let stem = p.file_stem().unwrap().to_str().unwrap();
        assert_eq!(stem.len(), 32);
        assert!(stem.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn full_http_urls_resolve_directly_and_cache_by_sha256() {
        let base = PathBuf::from("cache/images");
        let imdb_url = "https://m.media-amazon.com/images/M/MV5BMTk3NDE2NzI4NF5BMl5BanBnXkFtZTgwNzE1MzEyMTE@._V1_SX500.jpg";
        let (norm, resolved) = resolve_image_url("w342", imdb_url);
        assert_eq!(norm, imdb_url);
        assert_eq!(resolved, imdb_url);

        let p = disk_cache_path(&base, "w342", &norm);
        let normalized = p.to_string_lossy().replace('\\', "/");
        assert!(normalized.starts_with("cache/images/w342/"));
        assert!(normalized.ends_with(".jpg"));
        let stem = p.file_stem().unwrap().to_str().unwrap();
        assert_eq!(stem.len(), 32);
        assert!(stem.chars().all(|c| c.is_ascii_hexdigit()));

        let (tmdb_norm, tmdb_resolved) = resolve_image_url("w500", "/poster.webp");
        assert_eq!(tmdb_norm, "/poster.webp");
        assert_eq!(tmdb_resolved, "https://image.tmdb.org/t/p/w500/poster.webp");
    }

    #[test]
    fn banner_and_w780_resolve_high_res_amazon_and_tmdb_urls() {
        let imdb_sx342 = "https://m.media-amazon.com/images/M/MV5BTEST._V1_SX342.jpg";
        let (norm_342, url_342) = resolve_image_url("banner", imdb_sx342);
        assert_eq!(
            url_342,
            "https://m.media-amazon.com/images/M/MV5BTEST._V1_SX1080.jpg"
        );
        assert_eq!(norm_342, url_342);

        let imdb_sx500 = "https://m.media-amazon.com/images/M/MV5BTEST._V1_SX500.jpg";
        let (_, url_500) = resolve_image_url("w780", imdb_sx500);
        assert_eq!(
            url_500,
            "https://m.media-amazon.com/images/M/MV5BTEST._V1_SX1080.jpg"
        );

        let (tmdb_norm, tmdb_banner) = resolve_image_url("banner", "/xyz.jpg");
        assert_eq!(tmdb_norm, "/xyz.jpg");
        assert_eq!(tmdb_banner, "https://image.tmdb.org/t/p/w780/xyz.jpg");

        let (_, tmdb_w780) = resolve_image_url("w780", "xyz.jpg");
        assert_eq!(tmdb_w780, "https://image.tmdb.org/t/p/w780/xyz.jpg");
    }
}
