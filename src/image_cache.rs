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

    pub fn get_or_request_hero_banner(
        &mut self,
        ctx: &Context,
        image_path_or_url: &str,
        runtime: &tokio::runtime::Runtime,
        tx: &mpsc::Sender<AppEvent>,
    ) -> Option<TextureId> {
        let trimmed = image_path_or_url.trim();
        if trimmed.is_empty() {
            return None;
        }

        let (normalized_path, url) = resolve_image_url("banner", trimmed);
        let cache_key = format!("hero_wide:{normalized_path}");

        if let Some(handle) = self.textures.get(&cache_key) {
            return Some(handle.id());
        }

        if self.in_flight.contains(&cache_key) || self.failed.contains(&cache_key) {
            return None;
        }

        self.in_flight.insert(cache_key.clone());

        let disk_path = disk_cache_path(&self.cache_dir, "banner", &normalized_path);
        let http = self.http.clone();
        let ctx_clone = ctx.clone();
        let tx_clone = tx.clone();

        runtime.spawn(async move {
            let result = match load_or_download_image(&http, &disk_path, &url).await {
                Ok(decoded) => tokio::task::spawn_blocking(move || {
                    compose_widescreen_hero_banner(&decoded)
                })
                .await
                .map_err(|e| format!("Hero banner compose task failed: {e}")),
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

fn smoothstep01(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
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

/// Composes vertical/square posters into a seamless `1280 x 520` widescreen hero banner without
/// cropping the poster, while passing through genuine widescreen (`aspect >= 1.35`) artwork intact.
pub fn compose_widescreen_hero_banner(src: &DecodedImage) -> DecodedImage {
    if src.width == 0 || src.height == 0 || src.rgba.len() < src.width * src.height * 4 {
        return src.clone();
    }
    let src_aspect = src.width as f32 / (src.height.max(1) as f32);
    if src_aspect >= 1.35 {
        return src.clone();
    }

    const OUT_W: usize = 1280;
    const OUT_H: usize = 520;
    const AMB_W: usize = 96;
    const AMB_H: usize = 144;
    const BG_RGB: [f32; 3] = [8.0, 10.0, 15.0];

    // 1. Downsample source to 96 x 144 and apply 3-pass separable box blur (radius = 12)
    let mut amb = vec![0.0_f32; AMB_W * AMB_H * 3];
    for y in 0..AMB_H {
        let v = (y as f32 + 0.5) / AMB_H as f32;
        let sy = v * (src.height - 1) as f32;
        for x in 0..AMB_W {
            let u = (x as f32 + 0.5) / AMB_W as f32;
            let sx = u * (src.width - 1) as f32;
            let px = sample_rgba_bilinear(&src.rgba, src.width, src.height, sx, sy);
            let idx = (y * AMB_W + x) * 3;
            amb[idx] = px[0];
            amb[idx + 1] = px[1];
            amb[idx + 2] = px[2];
        }
    }
    separable_box_blur_rgb(&mut amb, AMB_W, AMB_H, 12, 3);

    // 2. Upscale ambient canvas to 1280 x 520 at 48% brightness over #080A0F + left obsidian vignette (x = 0..580)
    let mut out_rgba = vec![0_u8; OUT_W * OUT_H * 4];
    for y in 0..OUT_H {
        let fy = ((y as f32 + 0.5) / OUT_H as f32) * (AMB_H - 1) as f32;
        let y0 = fy.floor() as usize;
        let y1 = (y0 + 1).min(AMB_H - 1);
        let ty = fy - y0 as f32;

        for x in 0..OUT_W {
            let fx = ((x as f32 + 0.5) / OUT_W as f32) * (AMB_W - 1) as f32;
            let x0 = fx.floor() as usize;
            let x1 = (x0 + 1).min(AMB_W - 1);
            let tx = fx - x0 as f32;

            let i00 = (y0 * AMB_W + x0) * 3;
            let i10 = (y0 * AMB_W + x1) * 3;
            let i01 = (y1 * AMB_W + x0) * 3;
            let i11 = (y1 * AMB_W + x1) * 3;

            let left_blend = smoothstep01(x as f32 / 580.0);
            let dst_idx = (y * OUT_W + x) * 4;
            for c in 0..3 {
                let top = amb[i00 + c] + (amb[i10 + c] - amb[i00 + c]) * tx;
                let bot = amb[i01 + c] + (amb[i11 + c] - amb[i01 + c]) * tx;
                let blurred = top + (bot - top) * ty;
                let ambient = BG_RGB[c] * 0.52 + blurred * 0.48;
                let col = BG_RGB[c] + (ambient - BG_RGB[c]) * left_blend;
                out_rgba[dst_idx + c] = col.clamp(0.0, 255.0).round() as u8;
            }
            out_rgba[dst_idx + 3] = 255;
        }
    }

    // 3. Composite the complete, uncropped poster on the right (center_x = 920, fit_h = 448, top = 34)
    let fit_h: usize = 448;
    let fit_w = ((fit_h as f32 * src_aspect).round() as usize).clamp(1, OUT_W);
    let poster_left = (920_isize - (fit_w as isize / 2)).clamp(0, (OUT_W - fit_w) as isize) as usize;
    let poster_top: usize = 34;

    for py in 0..fit_h {
        let dst_y = poster_top + py;
        if dst_y >= OUT_H {
            break;
        }
        let ny = (py as f32 + 0.5) / fit_h as f32;
        let edge_y = smoothstep01((ny.min(1.0 - ny)) / 0.10);
        let sy = ny * (src.height - 1) as f32;

        for px in 0..fit_w {
            let dst_x = poster_left + px;
            if dst_x >= OUT_W {
                break;
            }
            let nx = (px as f32 + 0.5) / fit_w as f32;
            let edge_x = smoothstep01((nx.min(1.0 - nx)) / 0.16);
            let sx = nx * (src.width - 1) as f32;

            let src_px = sample_rgba_bilinear(&src.rgba, src.width, src.height, sx, sy);
            let alpha = edge_x * edge_y * (src_px[3] / 255.0);
            let dst_idx = (dst_y * OUT_W + dst_x) * 4;
            for c in 0..3 {
                let bg = out_rgba[dst_idx + c] as f32;
                let blended = bg * (1.0 - alpha) + src_px[c] * alpha;
                out_rgba[dst_idx + c] = blended.clamp(0.0, 255.0).round() as u8;
            }
            out_rgba[dst_idx + 3] = 255;
        }
    }

    DecodedImage {
        width: OUT_W,
        height: OUT_H,
        rgba: out_rgba,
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
    fn compose_widescreen_hero_banner_synthesizes_vertical_poster_and_passes_landscape_through() {
        // 500 x 750 vertical poster -> 1280 x 520 widescreen RGBA image
        let mut poster_rgba = vec![0_u8; 500 * 750 * 4];
        for y in 0..750 {
            for x in 0..500 {
                let idx = (y * 500 + x) * 4;
                poster_rgba[idx] = 220;
                poster_rgba[idx + 1] = 140;
                poster_rgba[idx + 2] = 60;
                poster_rgba[idx + 3] = 255;
            }
        }
        let vertical = DecodedImage {
            width: 500,
            height: 750,
            rgba: poster_rgba,
        };
        let composed = compose_widescreen_hero_banner(&vertical);
        assert_eq!(composed.width, 1280);
        assert_eq!(composed.height, 520);
        assert_eq!(composed.rgba.len(), 1280 * 520 * 4);

        // Left edge at x=0 is pure Noir Obsidian RGB(8, 10, 15)
        let left_idx = (260 * 1280) * 4;
        assert_eq!(
            &composed.rgba[left_idx..left_idx + 4],
            &[8, 10, 15, 255]
        );

        // Center of right showcase poster (x=920, y=258) preserves poster color uncropped
        let center_idx = (258 * 1280 + 920) * 4;
        assert!(composed.rgba[center_idx] >= 210);
        assert!(composed.rgba[center_idx + 1] >= 130);
        assert!(composed.rgba[center_idx + 2] >= 50);
        assert_eq!(composed.rgba[center_idx + 3], 255);

        // Existing 1280 x 720 landscape backdrop passes through unchanged
        let landscape = DecodedImage {
            width: 1280,
            height: 720,
            rgba: vec![99_u8; 1280 * 720 * 4],
        };
        let passthrough = compose_widescreen_hero_banner(&landscape);
        assert_eq!(passthrough.width, 1280);
        assert_eq!(passthrough.height, 720);
        assert_eq!(passthrough.rgba.len(), landscape.rgba.len());
        assert_eq!(passthrough.rgba[0], 99);
    }
}
