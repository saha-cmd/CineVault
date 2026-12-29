use crate::models::{AppEvent, DecodedImage};
use egui::{ColorImage, Context, TextureHandle, TextureId, TextureOptions};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

const TMDB_IMAGE_BASE: &str = "https://image.tmdb.org/t/p";

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CachedTexture {
    pub id: TextureId,
    pub size: egui::Vec2,
}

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
        self.get_cached_with_size(size, image_path_or_url)
            .map(|c| c.id)
    }

    pub fn get_cached_with_size(
        &self,
        size: &str,
        image_path_or_url: &str,
    ) -> Option<CachedTexture> {
        let trimmed = image_path_or_url.trim();
        if trimmed.is_empty() {
            return None;
        }
        let (normalized_path, _) = resolve_image_url(size, trimmed);
        let cache_key = make_cache_key(size, &normalized_path);
        self.textures.get(&cache_key).map(|handle| CachedTexture {
            id: handle.id(),
            size: handle.resolution_vec2(),
        })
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
        self.get_or_request_with_size(ctx, size, image_path_or_url, runtime, tx)
            .map(|c| c.id)
    }

    pub fn get_or_request_with_size(
        &mut self,
        ctx: &Context,
        size: &str,
        image_path_or_url: &str,
        runtime: &tokio::runtime::Runtime,
        tx: &mpsc::Sender<AppEvent>,
    ) -> Option<CachedTexture> {
        let trimmed = image_path_or_url.trim();
        if trimmed.is_empty() {
            return None;
        }

        let (normalized_path, url) = resolve_image_url(size, trimmed);
        let cache_key = make_cache_key(size, &normalized_path);

        if let Some(handle) = self.textures.get(&cache_key) {
            return Some(CachedTexture {
                id: handle.id(),
                size: handle.resolution_vec2(),
            });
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

    pub fn get_or_request_ambient_blur(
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
        let cache_key = format!("ambient_blur:{normalized_path}");

        if let Some(handle) = self.textures.get(&cache_key) {
            return Some(handle.id());
        }

        if self.in_flight.contains(&cache_key) || self.failed.contains(&cache_key) {
            return None;
        }

        self.in_flight.insert(cache_key.clone());

        // Check already-cached disk files across sizes before hitting network
        let mut existing_disk_path: Option<PathBuf> = None;
        for cand_size in ["hero", "w1280", "banner", "w780", "w500", "w342"] {
            let (norm_s, _) = resolve_image_url(cand_size, trimmed);
            let p = disk_cache_path(&self.cache_dir, cand_size, &norm_s);
            if p.is_file() {
                existing_disk_path = Some(p);
                break;
            }
        }
        let disk_path =
            existing_disk_path.unwrap_or_else(|| disk_cache_path(&self.cache_dir, size, &normalized_path));

        let http = self.http.clone();
        let ctx_clone = ctx.clone();
        let tx_clone = tx.clone();

        runtime.spawn(async move {
            let result = match load_or_download_image(&http, &disk_path, &url).await {
                Ok(decoded) => tokio::task::spawn_blocking(move || generate_ambient_blur_image(&decoded))
                    .await
                    .map_err(|e| format!("Ambient blur task failed: {e}")),
                Err(err) => Err(err),
            };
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

/// Rewrites IMDb / Amazon image URLs containing a `_V1_` resize token to the requested target width
/// (e.g. `_V1_SX1080.jpg` or `_V1_SX1280.jpg`) so hero banners render crisply.
pub fn resize_amazon_url_with_width(url: &str, target_sx: u32) -> String {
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
                    return format!(
                        "{}_V1_SX{target_sx}.jpg{}",
                        &trimmed[..idx],
                        &tail[q_idx..]
                    );
                }
                return format!("{}_V1_SX{target_sx}.jpg", &trimmed[..idx]);
            }
        }
    }
    trimmed.to_string()
}

pub fn resolve_image_url(size: &str, image_path_or_url: &str) -> (String, String) {
    let trimmed = image_path_or_url.trim();
    if is_remote_url(trimmed) {
        if matches!(size, "hero" | "w1280") {
            let hero_url = resize_amazon_url_with_width(trimmed, 1280);
            (hero_url.clone(), hero_url)
        } else if matches!(size, "banner" | "w780") {
            let banner_url = resize_amazon_url_with_width(trimmed, 1080);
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
        let tmdb_size = match size {
            "hero" | "w1280" => "w1280",
            "banner" => "w780",
            other => other,
        };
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
        if let Some(ct) = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
        {
            if !ct.trim().to_ascii_lowercase().starts_with("image/") {
                return Err(format!("Unexpected non-image Content-Type: {ct}"));
            }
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

/// Generates a compact, smoothly blurred & darkened ambient backdrop RGBA image off-thread
/// without baking any sharp foreground poster or text.
pub fn generate_ambient_blur_image(src: &DecodedImage) -> DecodedImage {
    if src.width == 0 || src.height == 0 || src.rgba.len() < src.width * src.height * 4 {
        return DecodedImage {
            width: 24,
            height: 24,
            rgba: [8_u8, 10, 15, 255].repeat(24 * 24),
        };
    }

    let max_dim = src.width.max(src.height) as f32;
    let scale = (96.0 / max_dim).min(1.0);
    let amb_w = ((src.width as f32 * scale).round() as usize).clamp(24, 96);
    let amb_h = ((src.height as f32 * scale).round() as usize).clamp(24, 96);

    let mut amb = vec![0.0_f32; amb_w * amb_h * 3];
    for y in 0..amb_h {
        let v = (y as f32 + 0.5) / amb_h as f32;
        let sy = v * (src.height - 1) as f32;
        for x in 0..amb_w {
            let u = (x as f32 + 0.5) / amb_w as f32;
            let sx = u * (src.width - 1) as f32;
            let px = sample_rgba_bilinear(&src.rgba, src.width, src.height, sx, sy);
            let idx = (y * amb_w + x) * 3;
            amb[idx] = px[0];
            amb[idx + 1] = px[1];
            amb[idx + 2] = px[2];
        }
    }

    let blur_radius = (amb_w.min(amb_h) / 5).clamp(6, 8);
    separable_box_blur_rgb(&mut amb, amb_w, amb_h, blur_radius, 3);

    const BG_RGB: [f32; 3] = [8.0, 10.0, 15.0];
    let mut out_rgba = vec![0_u8; amb_w * amb_h * 4];
    for i in 0..(amb_w * amb_h) {
        let r = amb[i * 3];
        let g = amb[i * 3 + 1];
        let b = amb[i * 3 + 2];
        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let sat = [
            r * 0.85 + luma * 0.15,
            g * 0.85 + luma * 0.15,
            b * 0.85 + luma * 0.15,
        ];
        let dst_idx = i * 4;
        for c in 0..3 {
            let darkened = sat[c] * 0.60;
            let tinted = darkened * 0.85 + BG_RGB[c] * 0.15;
            out_rgba[dst_idx + c] = tinted.clamp(0.0, 255.0).round() as u8;
        }
        out_rgba[dst_idx + 3] = 255;
    }

    DecodedImage {
        width: amb_w,
        height: amb_h,
        rgba: out_rgba,
    }
}

fn sample_rgba_bilinear(rgba: &[u8], w: usize, h: usize, sx: f32, sy: f32) -> [f32; 4] {
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return [8.0, 10.0, 15.0, 255.0];
    }
    let fx = sx.clamp(0.0, (w - 1) as f32);
    let fy = sy.clamp(0.0, (h - 1) as f32);
    let x0 = fx.floor() as usize;
    let y0 = fy.floor() as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let tx = fx - x0 as f32;
    let ty = fy - y0 as f32;

    let idx = |x: usize, y: usize| (y * w + x) * 4;
    let i00 = idx(x0, y0);
    let i10 = idx(x1, y0);
    let i01 = idx(x0, y1);
    let i11 = idx(x1, y1);

    let mut out = [0.0_f32; 4];
    for c in 0..4 {
        let p00 = rgba[i00 + c] as f32;
        let p10 = rgba[i10 + c] as f32;
        let p01 = rgba[i01 + c] as f32;
        let p11 = rgba[i11 + c] as f32;
        let top = p00 + (p10 - p00) * tx;
        let bot = p01 + (p11 - p01) * tx;
        out[c] = top + (bot - top) * ty;
    }
    out
}

fn separable_box_blur_rgb(buf: &mut [f32], w: usize, h: usize, radius: usize, passes: usize) {
    if w == 0 || h == 0 || radius == 0 || buf.len() < w * h * 3 {
        return;
    }
    let mut temp = vec![0.0_f32; w * h * 3];
    let diam = (radius * 2 + 1) as f32;
    let r = radius as isize;

    for _ in 0..passes {
        // Horizontal pass: buf -> temp
        for y in 0..h {
            let row = y * w;
            for x in 0..w {
                let mut sum = [0.0_f32; 3];
                for dx in -r..=r {
                    let sx = (x as isize + dx).clamp(0, (w - 1) as isize) as usize;
                    let idx = (row + sx) * 3;
                    sum[0] += buf[idx];
                    sum[1] += buf[idx + 1];
                    sum[2] += buf[idx + 2];
                }
                let out_idx = (row + x) * 3;
                temp[out_idx] = sum[0] / diam;
                temp[out_idx + 1] = sum[1] / diam;
                temp[out_idx + 2] = sum[2] / diam;
            }
        }
        // Vertical pass: temp -> buf
        for y in 0..h {
            for x in 0..w {
                let mut sum = [0.0_f32; 3];
                for dy in -r..=r {
                    let sy = (y as isize + dy).clamp(0, (h - 1) as isize) as usize;
                    let idx = (sy * w + x) * 3;
                    sum[0] += temp[idx];
                    sum[1] += temp[idx + 1];
                    sum[2] += temp[idx + 2];
                }
                let out_idx = (y * w + x) * 3;
                buf[out_idx] = sum[0] / diam;
                buf[out_idx + 1] = sum[1] / diam;
                buf[out_idx + 2] = sum[2] / diam;
            }
        }
    }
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

    #[test]
    fn w1280_and_hero_resolve_1280px_amazon_and_tmdb_urls() {
        let imdb_sx342 = "https://m.media-amazon.com/images/M/MV5BTEST._V1_SX342.jpg";
        let (norm, url) = resolve_image_url("w1280", imdb_sx342);
        assert_eq!(
            url,
            "https://m.media-amazon.com/images/M/MV5BTEST._V1_SX1280.jpg"
        );
        assert_eq!(norm, url);

        let (_, tmdb_hero) = resolve_image_url("w1280", "/xyz.jpg");
        assert_eq!(tmdb_hero, "https://image.tmdb.org/t/p/w1280/xyz.jpg");

        let metahub = "https://images.metahub.space/background/medium/tt0903747/img";
        assert_eq!(resolve_image_url("w1280", metahub).1, metahub);
    }

    #[test]
    fn generate_ambient_blur_image_produces_compact_darkened_blurred_rgba_without_baked_poster() {
        // Vertical 500x750 poster with sharp white stripe at center -> should blur smoothly and darken
        let mut poster_rgba = vec![0_u8; 500 * 750 * 4];
        for y in 0..750 {
            for x in 0..500 {
                let idx = (y * 500 + x) * 4;
                if (200..300).contains(&x) && (300..450).contains(&y) {
                    poster_rgba[idx] = 250;
                    poster_rgba[idx + 1] = 250;
                    poster_rgba[idx + 2] = 250;
                } else {
                    poster_rgba[idx] = 180;
                    poster_rgba[idx + 1] = 110;
                    poster_rgba[idx + 2] = 60;
                }
                poster_rgba[idx + 3] = 255;
            }
        }
        let vertical = DecodedImage {
            width: 500,
            height: 750,
            rgba: poster_rgba,
        };
        let blurred = generate_ambient_blur_image(&vertical);
        assert!(blurred.width >= 24 && blurred.width <= 96);
        assert!(blurred.height >= 24 && blurred.height <= 96);
        assert_eq!(blurred.rgba.len(), blurred.width * blurred.height * 4);

        // Every pixel has full alpha=255 and is darkened relative to bright white (250)
        for px in blurred.rgba.chunks_exact(4) {
            assert_eq!(px[3], 255);
            assert!(px[0] <= 170 && px[1] <= 170 && px[2] <= 170);
        }

        // Panoramic 1920x400 image also generates compact blurred ambient texture
        let pano = DecodedImage {
            width: 1920,
            height: 400,
            rgba: vec![160_u8; 1920 * 400 * 4],
        };
        let pano_blur = generate_ambient_blur_image(&pano);
        assert_eq!(pano_blur.width, 96);
        assert!(pano_blur.height >= 24 && pano_blur.height <= 96);
    }
}
