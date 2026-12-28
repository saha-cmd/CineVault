use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

static EMBED_SERVER_PORT: OnceLock<Result<u16, String>> = OnceLock::new();
static STAGE_REGISTRY: OnceLock<Mutex<HashMap<String, HeroStageMeta>>> = OnceLock::new();
static NEXT_STAGE_ID: AtomicU64 = AtomicU64::new(1);
static SESSION_TRAILER_MUTED: AtomicBool = AtomicBool::new(true);

pub fn is_session_muted() -> bool {
    SESSION_TRAILER_MUTED.load(Ordering::Relaxed)
}

pub fn set_session_muted(muted: bool) {
    SESSION_TRAILER_MUTED.store(muted, Ordering::Relaxed);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrailerIpcEvent {
    Ready,
    Unmute,
    Mute,
    Pause,
    Play,
    Pip,
    Hide,
    OpenYoutube,
    Fullscreen,
    ExitFullscreen,
}

impl TrailerIpcEvent {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "ready" => Some(Self::Ready),
            "unmute" => Some(Self::Unmute),
            "mute" => Some(Self::Mute),
            "pause" => Some(Self::Pause),
            "play" => Some(Self::Play),
            "pip" => Some(Self::Pip),
            "hide" => Some(Self::Hide),
            "open_youtube" => Some(Self::OpenYoutube),
            "fullscreen" => Some(Self::Fullscreen),
            "exit_fullscreen" => Some(Self::ExitFullscreen),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct HeroStageMeta {
    pub title: String,
    pub original_title: String,
    pub tagline: String,
    pub category_label: String,
    pub category_bg_hex: String,
    pub category_fg_hex: String,
    pub release_year: String,
    pub rating_label: Option<String>,
    pub rotten_tomatoes: Option<String>,
    pub duration_parts: Vec<String>,
    pub genres: Vec<String>,
    pub overview: String,
    pub poster_disk_path: Option<PathBuf>,
    pub poster_fallback_url: Option<String>,
}

fn stage_registry() -> &'static Mutex<HashMap<String, HeroStageMeta>> {
    STAGE_REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn register_hero_stage(meta: HeroStageMeta) -> String {
    let id = format!("s{}", NEXT_STAGE_ID.fetch_add(1, Ordering::Relaxed));
    if let Ok(mut guard) = stage_registry().lock() {
        guard.insert(id.clone(), meta);
    }
    id
}

fn unregister_hero_stage(stage_id: &str) {
    if let Ok(mut guard) = stage_registry().lock() {
        guard.remove(stage_id);
    }
}

fn get_hero_stage(stage_id: &str) -> Option<HeroStageMeta> {
    stage_registry()
        .lock()
        .ok()
        .and_then(|guard| guard.get(stage_id).cloned())
}

/// Validates that a YouTube video ID is a clean 11-character identifier.
fn is_valid_youtube_id(id: &str) -> bool {
    id.len() == 11
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Extracts an 11-character YouTube video ID from standard watch, short, or embed URLs.
/// Returns `None` for search URLs (such as `youtube.com/results?search_query=...`) or invalid URLs.
pub fn extract_youtube_video_id(url: &str) -> Option<String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return None;
    }

    let without_fragment = trimmed.split('#').next().unwrap_or(trimmed);
    let after_scheme = without_fragment
        .strip_prefix("https://")
        .or_else(|| without_fragment.strip_prefix("http://"))?;

    let (authority, rest) = match after_scheme.find('/') {
        Some(idx) => (&after_scheme[..idx], &after_scheme[idx..]),
        None => (after_scheme, ""),
    };
    let host = authority
        .split('@')
        .next_back()
        .unwrap_or(authority)
        .split(':')
        .next()
        .unwrap_or(authority)
        .to_ascii_lowercase();

    let (path, query) = match rest.find('?') {
        Some(idx) => (&rest[..idx], Some(&rest[idx + 1..])),
        None => (rest, None),
    };

    if host == "youtu.be" {
        let candidate = path.trim_start_matches('/').split('/').next().unwrap_or("");
        return is_valid_youtube_id(candidate).then(|| candidate.to_string());
    }

    let is_youtube_host = matches!(
        host.as_str(),
        "youtube.com"
            | "www.youtube.com"
            | "m.youtube.com"
            | "music.youtube.com"
            | "youtube-nocookie.com"
            | "www.youtube-nocookie.com"
    );
    if !is_youtube_host {
        return None;
    }

    if path == "/results" || path.starts_with("/results/") {
        return None;
    }

    if path == "/watch" || path == "/watch/" {
        if let Some(q) = query {
            for pair in q.split('&') {
                if let Some((k, v)) = pair.split_once('=') {
                    if k == "v" && is_valid_youtube_id(v) {
                        return Some(v.to_string());
                    }
                }
            }
        }
        return None;
    }

    for prefix in ["/embed/", "/shorts/", "/live/"] {
        if let Some(tail) = path.strip_prefix(prefix) {
            let candidate = tail.split('/').next().unwrap_or("");
            if is_valid_youtube_id(candidate) {
                return Some(candidate.to_string());
            }
        }
    }

    None
}

/// Returns `true` only for live-action Movies (`!is_anime && media_type == "movie"`).
/// All Anime and Web Series use the static poster Hero Banner instead of the YouTube player.
pub fn supports_inline_trailer(item: &crate::models::MediaItem) -> bool {
    !item.is_anime && item.media_type.eq_ignore_ascii_case("movie")
}

/// Strictly inspects `item.trailer_url` and returns the valid 11-character YouTube video ID
/// only if a directly playable watch/short/embed trailer exists. Treats `None`, empty strings,
/// and generic YouTube search URLs as `None`.
pub fn playable_trailer_video_id(item: &crate::models::MediaItem) -> Option<String> {
    if !supports_inline_trailer(item) {
        return None;
    }
    item.trailer_url
        .as_deref()
        .and_then(extract_youtube_video_id)
}

fn scan_json_video_id_after(haystack: &str, marker: &str) -> Option<String> {
    let mut rest = haystack;
    while let Some(idx) = rest.find(marker) {
        let after = &rest[idx + marker.len()..];
        if after.len() >= 11 {
            let candidate = &after[..11];
            let closed_quote = after.as_bytes().get(11) == Some(&b'"');
            if closed_quote && is_valid_youtube_id(candidate) {
                return Some(candidate.to_string());
            }
        }
        rest = after;
    }
    None
}

/// Parses YouTube search results HTML (`ytInitialData`) to extract the first valid 11-char video ID,
/// preferring `"videoRenderer":{"videoId":"..."` entries before generic `"videoId":"..."` matches.
pub fn extract_first_video_id_from_youtube_search_html(html: &str) -> Option<String> {
    if let Some(id) = scan_json_video_id_after(html, "\"videoRenderer\":{\"videoId\":\"") {
        return Some(id);
    }
    if let Some(vr_idx) = html.find("\"videoRenderer\":{") {
        let mut window_end = (vr_idx + 400).min(html.len());
        while window_end < html.len() && !html.is_char_boundary(window_end) {
            window_end += 1;
        }
        if let Some(id) = scan_json_video_id_after(&html[vr_idx..window_end], "\"videoId\":\"") {
            return Some(id);
        }
    }
    scan_json_video_id_after(html, "\"videoId\":\"")
}

/// Fetches a directly playable YouTube trailer URL cleanly without any API keys by querying
/// YouTube search results for `"{title} {year} official trailer"`.
pub async fn fetch_keyless_youtube_trailer(
    client: &reqwest::Client,
    title: &str,
    year: &str,
) -> Option<String> {
    if title.trim().is_empty() {
        return None;
    }
    let mut tokens: Vec<&str> = title.split_whitespace().collect();
    let trimmed_year = year.trim();
    if !trimmed_year.is_empty() {
        tokens.push(trimmed_year);
    }
    tokens.push("official");
    tokens.push("trailer");
    let query = tokens.join(" ");
    let encoded_query = crate::imdb::encode_uri_component(&query);
    let url = format!("https://www.youtube.com/results?search_query={encoded_query}");

    const YT_DESKTOP_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

    let resp = crate::media_service::send_with_retry(|| {
        client
            .get(&url)
            .header(reqwest::header::USER_AGENT, YT_DESKTOP_UA)
            .header(reqwest::header::ACCEPT_LANGUAGE, "en-US,en;q=0.9")
    })
    .await
    .ok()?;

    if !resp.status().is_success() {
        return None;
    }

    let html = resp.text().await.ok()?;
    let video_id = extract_first_video_id_from_youtube_search_html(&html)?;
    Some(format!("https://www.youtube.com/watch?v={video_id}"))
}

fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn to_js_literal<T: serde::Serialize>(val: &T) -> String {
    serde_json::to_string(val)
        .unwrap_or_else(|_| "null".to_string())
        .replace("</", "<\\/")
}

/// Builds the full-bleed Hero Background Cinema Stage + Foreground HUD HTML document served on loopback.
pub fn build_embed_html_with_stage(
    video_id: &str,
    mode: &str,
    stage_id: Option<&str>,
    meta: Option<&HeroStageMeta>,
    initial_muted: bool,
) -> String {
    let default_meta = HeroStageMeta::default();
    let m = meta.unwrap_or(&default_meta);
    let initial_mode = if mode == "pip" { "pip" } else { "hero" };

    let title_html = escape_html(if m.title.is_empty() {
        "Official Trailer"
    } else {
        &m.title
    });
    let orig_html = if !m.original_title.is_empty() && m.original_title != m.title {
        format!(
            "<div class=\"orig-title\">{}</div>",
            escape_html(&m.original_title)
        )
    } else {
        String::new()
    };
    let tagline_html = if !m.tagline.trim().is_empty() {
        format!(
            "<div class=\"tagline\">“{}”</div>",
            escape_html(m.tagline.trim())
        )
    } else {
        String::new()
    };

    let cat_label = if m.category_label.is_empty() {
        "MOVIE"
    } else {
        &m.category_label
    };
    let cat_bg = if m.category_bg_hex.is_empty() {
        "#1E3A8A"
    } else {
        &m.category_bg_hex
    };
    let cat_fg = if m.category_fg_hex.is_empty() {
        "#93C5FD"
    } else {
        &m.category_fg_hex
    };

    let mut meta_items = vec![format!(
        "<span class=\"cat-pill\" style=\"background:{};color:{};\">{}</span>",
        escape_html(cat_bg),
        escape_html(cat_fg),
        escape_html(&cat_label.to_ascii_uppercase())
    )];
    if !m.release_year.is_empty() {
        meta_items.push(format!(
            "<span class=\"meta-sep\">•</span><span class=\"meta-txt\">{}</span>",
            escape_html(&m.release_year)
        ));
    }
    if let Some(ref rating) = m.rating_label {
        meta_items.push(format!(
            "<span class=\"meta-sep\">•</span><span class=\"meta-rating\">{}</span>",
            escape_html(rating)
        ));
    }
    if let Some(ref rt) = m.rotten_tomatoes {
        meta_items.push(format!(
            "<span class=\"meta-sep\">•</span><span class=\"meta-rt\">🍅 {}</span>",
            escape_html(rt)
        ));
    }
    for part in &m.duration_parts {
        meta_items.push(format!(
            "<span class=\"meta-sep\">•</span><span class=\"meta-txt\">{}</span>",
            escape_html(part)
        ));
    }
    let meta_row_html = meta_items.join("");

    let genres_html = if !m.genres.is_empty() {
        let chips: String = m
            .genres
            .iter()
            .take(5)
            .map(|g| format!("<span class=\"genre-chip\">{}</span>", escape_html(g)))
            .collect();
        format!("<div class=\"genres-row\">{chips}</div>")
    } else {
        String::new()
    };

    let overview_text = if m.overview.trim().is_empty() {
        "No synopsis available."
    } else {
        m.overview.trim()
    };
    let overview_html = escape_html(overview_text);

    let local_poster_url = stage_id
        .filter(|_| m.poster_disk_path.as_ref().is_some_and(|p| p.is_file()))
        .map(|sid| format!("/poster?stage={sid}"));
    let fallback_poster_url = m.poster_fallback_url.as_deref().unwrap_or("");
    let primary_poster_src = local_poster_url.as_deref().unwrap_or(fallback_poster_url);
    let poster_html = if !primary_poster_src.is_empty() {
        format!(
            "<img id=\"poster-img\" src=\"{}\" data-fallback=\"{}\" alt=\"Poster\" onerror=\"if(this.dataset.fallback && this.src !== this.dataset.fallback){{this.src=this.dataset.fallback;this.dataset.fallback='';}}else{{this.style.display='none';document.getElementById('poster-empty').style.display='flex';}}\"><div id=\"poster-empty\" class=\"poster-empty\" style=\"display:none;\">No Poster</div>",
            escape_html(primary_poster_src),
            escape_html(fallback_poster_url)
        )
    } else {
        "<div id=\"poster-empty\" class=\"poster-empty\">No Poster</div>".to_string()
    };

    let mute_class = if initial_muted {
        "icon-ctrl is-muted"
    } else {
        "icon-ctrl"
    };
    let mute_label = if initial_muted {
        "Unmute trailer"
    } else {
        "Mute trailer"
    };
    let mute_svg = if initial_muted {
        "<svg viewBox=\"0 0 24 24\" data-state=\"muted\"><polygon points=\"11 5 6 9 2 9 2 15 6 15 11 19 11 5\"/><line x1=\"22\" y1=\"9\" x2=\"16\" y2=\"15\"/><line x1=\"16\" y1=\"9\" x2=\"22\" y2=\"15\"/></svg>"
    } else {
        "<svg viewBox=\"0 0 24 24\" data-state=\"unmuted\"><polygon points=\"11 5 6 9 2 9 2 15 6 15 11 19 11 5\"/><path d=\"M15.54 8.46a5 5 0 0 1 0 7.07\"/><path d=\"M19.07 4.93a10 10 0 0 1 0 14.14\"/></svg>"
    };

    let vid_js = to_js_literal(&video_id);
    let mode_js = to_js_literal(&initial_mode);
    let muted_js = if initial_muted { "true" } else { "false" };

    format!(
        r##"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta name="referrer" content="strict-origin-when-cross-origin">
<style>
  * {{ box-sizing: border-box; }}
  html, body {{
    margin: 0;
    padding: 0;
    width: 100%;
    height: 100%;
    background: #080A0F;
    overflow: hidden;
    user-select: none;
    font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
  }}
  #hero-stage {{
    position: relative;
    width: 100%;
    height: 100%;
    border-radius: 14px;
    overflow: hidden;
    border: 1px solid #252E3D;
    background: #080A0F;
  }}
  #hero-stage.mode-pip {{
    border-radius: 0;
    border: none;
    background: #000000;
  }}
  #hero-stage.mode-fullscreen {{
    border-radius: 0;
    border: none;
    background: #000000;
    cursor: pointer;
  }}
  #hero-stage.mode-fullscreen #video-layer {{
    background: #000000;
  }}
  #video-layer {{
    position: absolute;
    inset: 0;
    overflow: hidden;
    z-index: 1;
    background: #05070B;
  }}
  #yt-player {{
    position: absolute;
    top: 50%;
    left: 50%;
    width: 100%;
    height: 100%;
    border: 0;
    object-fit: cover;
    transform: translate(-50%, -50%) scale(1.22);
    pointer-events: none;
  }}
  #hero-stage.mode-pip #yt-player {{
    inset: 0;
    top: 0;
    left: 0;
    width: 100% !important;
    height: 100% !important;
    transform: none !important;
    pointer-events: none !important;
  }}
  #hero-stage.mode-fullscreen #yt-player {{
    transform: translate(-50%, -50%) !important;
    object-fit: contain;
    pointer-events: none !important;
  }}
  #video-veil {{
    position: absolute;
    inset: 0;
    background: #080A0F;
    pointer-events: none;
    opacity: 1;
    transition: opacity 180ms ease;
    z-index: 2;
  }}
  #scrim-layer {{
    position: absolute;
    inset: 0;
    z-index: 3;
    pointer-events: none;
    background: linear-gradient(90deg, rgba(8,10,15,0.92) 0%, rgba(8,10,15,0.78) 42%, rgba(8,10,15,0.26) 68%, rgba(8,10,15,0.12) 100%);
  }}
  #hero-stage.mode-pip #scrim-layer,
  #hero-stage.mode-pip #hud-layer,
  #hero-stage.mode-pip #scrubber-bar,
  #hero-stage.mode-pip #btn-fullscreen,
  #hero-stage.mode-fullscreen #scrim-layer,
  #hero-stage.mode-fullscreen #hud-layer,
  #hero-stage.mode-fullscreen #scrubber-bar,
  #hero-stage.mode-fullscreen #btn-fullscreen {{
    display: none;
  }}
  #hud-layer {{
    position: relative;
    z-index: 4;
    width: 100%;
    height: 100%;
    padding: 20px 22px;
    display: flex;
    align-items: flex-start;
    gap: 24px;
    color: #F8FAFC;
  }}
  .poster-box {{
    width: 210px;
    height: 304px;
    flex: 0 0 210px;
    border-radius: 12px;
    border: 1.5px solid #334155;
    overflow: hidden;
    background: #1B222F;
  }}
  .poster-box img {{
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }}
  .poster-empty {{
    width: 100%;
    height: 100%;
    display: flex;
    align-items: center;
    justify-content: center;
    color: #9CA3AF;
    font-size: 13.5px;
  }}
  .info-col {{
    max-width: 560px;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }}
  .title {{
    font-size: 30px;
    font-weight: 700;
    line-height: 1.15;
    color: #F8FAFC;
    margin: 0 0 4px 0;
    overflow: hidden;
    text-overflow: ellipsis;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    -webkit-box-orient: vertical;
  }}
  .orig-title {{
    font-size: 13px;
    color: #9CA3AF;
    margin-bottom: 4px;
  }}
  .tagline {{
    font-size: 14px;
    font-style: italic;
    color: #E8C988;
    margin-bottom: 8px;
  }}
  .meta-row {{
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    margin-bottom: 8px;
  }}
  .cat-pill {{
    font-size: 11px;
    font-weight: 700;
    padding: 2px 8px;
    border-radius: 5px;
    letter-spacing: 0.03em;
  }}
  .meta-sep {{
    font-size: 13px;
    color: #64748B;
  }}
  .meta-txt {{
    font-size: 13px;
    color: #CBD5E1;
  }}
  .meta-rating {{
    font-size: 13px;
    font-weight: 700;
    color: #FBBF24;
  }}
  .meta-rt {{
    font-size: 13px;
    font-weight: 700;
    color: #FB7185;
  }}
  .genres-row {{
    display: flex;
    flex-wrap: wrap;
    gap: 7px;
    margin-bottom: 8px;
  }}
  .genre-chip {{
    font-size: 11.5px;
    color: #E2E8F0;
    background: rgba(30, 37, 50, 0.85);
    border: 1px solid #334155;
    border-radius: 11px;
    padding: 3px 10px;
  }}
  .synopsis-label {{
    font-size: 14px;
    font-weight: 700;
    color: #F8FAFC;
    margin: 2px 0 3px 0;
  }}
  .synopsis {{
    font-size: 13px;
    line-height: 1.42;
    color: #D1D5DB;
    overflow: hidden;
    display: -webkit-box;
    -webkit-line-clamp: 4;
    -webkit-box-orient: vertical;
  }}
  .controls-row {{
    display: inline-flex;
    align-items: center;
    gap: 10px;
    margin-top: 12px;
  }}
  .icon-ctrl {{
    width: 32px;
    height: 32px;
    padding: 0;
    border-radius: 50%;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    cursor: pointer;
    background: rgba(15, 20, 30, 0.48);
    color: #E2E8F0;
    border: 1px solid rgba(255, 255, 255, 0.14);
    backdrop-filter: blur(8px);
    -webkit-backdrop-filter: blur(8px);
    transition: background 140ms ease, border-color 140ms ease, color 140ms ease, transform 140ms ease;
  }}
  .icon-ctrl:hover {{
    background: rgba(255, 255, 255, 0.14);
    border-color: rgba(255, 255, 255, 0.28);
    color: #FFFFFF;
    transform: translateY(-1px);
  }}
  .icon-ctrl svg {{
    width: 15px;
    height: 15px;
    stroke: currentColor;
    stroke-width: 1.85;
    fill: none;
    stroke-linecap: round;
    stroke-linejoin: round;
    pointer-events: none;
  }}
  .icon-ctrl.is-muted {{
    background: rgba(232, 176, 75, 0.24);
    border-color: rgba(232, 176, 75, 0.58);
    color: #FDE68A;
  }}
  .icon-ctrl.is-muted:hover {{
    background: rgba(232, 176, 75, 0.36);
    border-color: rgba(243, 195, 104, 0.72);
    color: #FFFFFF;
  }}
  .icon-ctrl.hide-ctrl:hover {{
    background: rgba(244, 63, 94, 0.20);
    border-color: rgba(251, 113, 133, 0.38);
    color: #FECDD3;
  }}
  #scrubber-bar {{
    position: absolute;
    right: 20px;
    bottom: 14px;
    z-index: 4;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 5px 10px;
    border-radius: 8px;
    background: rgba(8, 10, 15, 0.68);
    backdrop-filter: blur(10px);
    -webkit-backdrop-filter: blur(10px);
    border: 1px solid rgba(148, 163, 184, 0.22);
  }}
  .scrub-track {{
    width: 150px;
    height: 5px;
    border-radius: 999px;
    background: rgba(255, 255, 255, 0.2);
    cursor: pointer;
    overflow: hidden;
    position: relative;
  }}
  .scrub-fill {{
    height: 100%;
    width: 0%;
    background: linear-gradient(90deg, #D99B26 0%, #F3C368 100%);
    border-radius: 999px;
  }}
  .time-readout {{
    font-size: 11.5px;
    color: #E2E8F0;
    font-variant-numeric: tabular-nums;
  }}
  #pip-controls {{
    display: none;
    position: absolute;
    left: 8px;
    right: 8px;
    bottom: 8px;
    z-index: 4;
    align-items: center;
    gap: 8px;
    padding: 5px 8px;
    border-radius: 8px;
    background: rgba(8, 10, 15, 0.78);
    backdrop-filter: blur(8px);
    opacity: 0;
    transition: opacity 0.16s ease;
  }}
  #hero-stage.mode-pip #pip-controls {{
    display: flex;
  }}
  #hero-stage.mode-pip:hover #pip-controls {{
    opacity: 1;
  }}
  .pip-mini-btn {{
    background: rgba(30, 41, 59, 0.75);
    border: 1px solid rgba(148, 163, 184, 0.3);
    border-radius: 6px;
    color: #F8FAFC;
    font-size: 11px;
    font-weight: 600;
    padding: 3px 8px;
    cursor: pointer;
  }}
  #btn-fullscreen {{
    position: absolute;
    top: 16px;
    right: 16px;
    z-index: 6;
    height: 30px;
    padding: 0 13px;
    border-radius: 999px;
    background: rgba(15, 20, 30, 0.68);
    border: 1px solid rgba(255, 255, 255, 0.22);
    backdrop-filter: blur(8px);
    -webkit-backdrop-filter: blur(8px);
    color: #F8FAFC;
    font-size: 12.5px;
    font-weight: 600;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    cursor: pointer;
    transition: background 140ms ease, border-color 140ms ease, color 140ms ease, transform 140ms ease;
  }}
  #btn-fullscreen:hover {{
    background: rgba(232, 176, 75, 0.26);
    border-color: #E8B04B;
    color: #FFFFFF;
    transform: translateY(-1px);
  }}
  #fullscreen-top-bar {{
    display: none;
    position: absolute;
    top: 18px;
    right: 20px;
    z-index: 8;
    align-items: center;
    gap: 8px;
    cursor: default;
    opacity: 0.78;
    transition: opacity 150ms ease;
  }}
  #hero-stage.mode-fullscreen #fullscreen-top-bar {{
    display: flex;
  }}
  #hero-stage.mode-fullscreen:hover #fullscreen-top-bar,
  #fullscreen-top-bar:hover {{
    opacity: 1;
  }}
  .fs-top-pill {{
    height: 32px;
    padding: 0 14px;
    border-radius: 999px;
    background: rgba(15, 20, 30, 0.74);
    border: 1px solid rgba(255, 255, 255, 0.22);
    backdrop-filter: blur(8px);
    -webkit-backdrop-filter: blur(8px);
    color: #F8FAFC;
    font-size: 12.5px;
    font-weight: 600;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 7px;
    cursor: pointer;
    transition: background 140ms ease, border-color 140ms ease, color 140ms ease;
  }}
  .fs-top-pill:hover {{
    background: rgba(232, 176, 75, 0.26);
    border-color: #E8B04B;
    color: #FFFFFF;
  }}
  .fs-top-pill svg {{
    width: 15px;
    height: 15px;
    flex: 0 0 15px;
    pointer-events: none;
  }}
  #fullscreen-controls {{
    display: none;
    position: absolute;
    left: 24px;
    right: 24px;
    bottom: 20px;
    z-index: 7;
    align-items: center;
    gap: 10px;
    padding: 8px 14px;
    border-radius: 12px;
    background: rgba(8, 10, 15, 0.78);
    border: 1px solid rgba(148, 163, 184, 0.24);
    backdrop-filter: blur(10px);
    -webkit-backdrop-filter: blur(10px);
    cursor: default;
    opacity: 0;
    transition: opacity 160ms ease;
  }}
  #hero-stage.mode-fullscreen #fullscreen-controls {{
    display: flex;
  }}
  #hero-stage.mode-fullscreen:hover #fullscreen-controls,
  #fullscreen-controls:hover {{
    opacity: 1;
  }}
  #fullscreen-controls .scrub-track {{
    flex: 1;
    width: auto;
    height: 6px;
  }}
  .seek-ctrl {{
    position: relative;
  }}
  .seek-ctrl svg {{
    width: 16px;
    height: 16px;
  }}
  .seek-ctrl .seek-num {{
    position: absolute;
    font-size: 7.5px;
    font-weight: 700;
    line-height: 1;
    color: currentColor;
    margin-top: 1px;
    pointer-events: none;
  }}
  #fs-volume-slider {{
    -webkit-appearance: none;
    appearance: none;
    width: 86px;
    height: 5px;
    border-radius: 999px;
    outline: none;
    cursor: pointer;
    --vol-pct: 100%;
    background: linear-gradient(90deg, #E8B04B 0%, #E8B04B var(--vol-pct), rgba(255, 255, 255, 0.22) var(--vol-pct), rgba(255, 255, 255, 0.22) 100%);
  }}
  #fs-volume-slider::-webkit-slider-thumb {{
    -webkit-appearance: none;
    appearance: none;
    width: 12px;
    height: 12px;
    border-radius: 50%;
    background: #F8FAFC;
    border: 1.5px solid #E8B04B;
    box-shadow: 0 1px 4px rgba(0, 0, 0, 0.45);
    cursor: pointer;
  }}
</style>
</head>
<body>
<div id="hero-stage" class="mode-{initial_mode}">
  <div id="video-layer">
    <div id="yt-player" tabindex="-1" aria-hidden="true"></div>
  </div>
  <div id="video-veil"></div>
  <div id="scrim-layer"></div>
  <div id="hud-layer">
    <div class="poster-box">{poster_html}</div>
    <div class="info-col">
      <div class="title">{title_html}</div>
      {orig_html}
      {tagline_html}
      <div class="meta-row">{meta_row_html}</div>
      {genres_html}
      <div class="synopsis-label">Synopsis:</div>
      <div class="synopsis">{overview_html}</div>
      <div class="controls-row">
        <button id="btn-mute" class="{mute_class}" type="button" aria-label="{mute_label}" title="{mute_label}" onclick="toggleMute()">{mute_svg}</button>
        <button id="btn-play" class="icon-ctrl" type="button" aria-label="Pause trailer" title="Pause trailer" onclick="togglePlay()"><svg viewBox="0 0 24 24"><rect x="6" y="4" width="4" height="16" rx="1"/><rect x="14" y="4" width="4" height="16" rx="1"/></svg></button>
        <button id="btn-pip" class="icon-ctrl" type="button" aria-label="Dock to Mini Player" title="Mini Player" onclick="postIpc('pip')"><svg viewBox="0 0 24 24"><rect x="2" y="4" width="20" height="15" rx="2"/><rect x="12" y="11" width="7" height="5" rx="1"/></svg></button>
        <button id="btn-hide" class="icon-ctrl hide-ctrl" type="button" aria-label="Hide background video" title="Hide Video" onclick="postIpc('hide')"><svg viewBox="0 0 24 24"><path d="M17.94 17.94A10.07 10.07 0 0 1 12 20c-7 0-11-8-11-8a18.45 18.45 0 0 1 5.06-5.94"/><path d="M9.9 4.24A9.12 9.12 0 0 1 12 4c7 0 11 8 11 8a18.5 18.5 0 0 1-2.16 3.19"/><path d="M14.12 14.12a3 3 0 1 1-4.24-4.24"/><line x1="1" y1="1" x2="23" y2="23"/></svg></button>
      </div>
    </div>
  </div>
  <button id="btn-fullscreen" type="button" aria-label="Watch Trailer" title="Watch Trailer in Fullscreen" onclick="postIpc('fullscreen')">Watch Trailer</button>
  <div id="fullscreen-top-bar">
    <button id="fs-btn-youtube" class="fs-top-pill" type="button" aria-label="Open in YouTube" title="Open trailer on YouTube"><svg viewBox="0 0 24 24"><path fill="#EF4444" d="M23.5 6.2a3 3 0 0 0-2.1-2.1C19.5 3.6 12 3.6 12 3.6s-7.5 0-9.4.5A3 3 0 0 0 .5 6.2 31.4 31.4 0 0 0 0 12a31.4 31.4 0 0 0 .5 5.8 3 3 0 0 0 2.1 2.1c1.9.5 9.4.5 9.4.5s7.5 0 9.4-.5a3 3 0 0 0 2.1-2.1A31.4 31.4 0 0 0 24 12a31.4 31.4 0 0 0-.5-5.8z"/><polygon fill="#FFFFFF" points="9.6 15.6 15.8 12 9.6 8.4 9.6 15.6"/></svg><span>Open in YouTube</span></button>
    <button id="btn-exit-fullscreen" class="fs-top-pill" type="button" aria-label="Exit Fullscreen" title="Exit Fullscreen (Esc)">✕ Exit Fullscreen</button>
  </div>
  <div id="scrubber-bar">
    <div id="scrub-track" class="scrub-track" onpointerdown="startScrub(event, this)">
      <div id="scrub-fill" class="scrub-fill"></div>
    </div>
    <span id="time-readout" class="time-readout">0:00 / 0:00</span>
  </div>
  <div id="fullscreen-controls">
    <button id="fs-btn-back5" class="icon-ctrl seek-ctrl" type="button" aria-label="Rewind 5 seconds" title="Back 5 seconds"><svg viewBox="0 0 24 24"><path d="M3 12a9 9 0 1 0 3-6.7L3 8"/><polyline points="3 3 3 8 8 8"/></svg><span class="seek-num">5</span></button>
    <button id="fs-btn-play" class="icon-ctrl" type="button" aria-label="Pause trailer" title="Pause trailer"><svg viewBox="0 0 24 24"><rect x="6" y="4" width="4" height="16" rx="1"/><rect x="14" y="4" width="4" height="16" rx="1"/></svg></button>
    <button id="fs-btn-fwd5" class="icon-ctrl seek-ctrl" type="button" aria-label="Forward 5 seconds" title="Forward 5 seconds"><svg viewBox="0 0 24 24"><path d="M21 12a9 9 0 1 1-3-6.7L21 8"/><polyline points="21 3 21 8 16 8"/></svg><span class="seek-num">5</span></button>
    <button id="fs-btn-mute" class="{mute_class}" type="button" aria-label="{mute_label}" title="{mute_label}">{mute_svg}</button>
    <input id="fs-volume-slider" type="range" min="0" max="100" step="1" value="100" aria-label="Volume" title="Volume">
    <div id="fs-scrub-track" class="scrub-track" onpointerdown="startScrub(event, this)">
      <div id="fs-scrub-fill" class="scrub-fill"></div>
    </div>
    <span id="fs-time-readout" class="time-readout">0:00 / 0:00</span>
  </div>
  <div id="pip-controls">
    <button id="pip-btn-play" class="pip-mini-btn" onclick="togglePlay()">⏸</button>
    <button id="pip-btn-mute" class="pip-mini-btn" onclick="toggleMute()">🔊</button>
    <div class="scrub-track" style="flex:1;" onpointerdown="startScrub(event, this)">
      <div id="pip-scrub-fill" class="scrub-fill"></div>
    </div>
  </div>
</div>
<script>
  const VIDEO_ID = {vid_js};
  let stageMode = {mode_js};
  let isMuted = {muted_js};
  let currentVolume = 100;
  let lastNonZeroVolume = 100;
  let isPaused = false;
  let player = null;
  let stagePointerDownValid = false;

  function postIpc(msg) {{
    try {{
      if (window.ipc && typeof window.ipc.postMessage === 'function') {{
        window.ipc.postMessage(String(msg));
      }}
    }} catch (_) {{}}
  }}

  function fitCoverVideo() {{
    const stage = document.getElementById('hero-stage');
    const el = document.getElementById('yt-player');
    if (!stage || !el) return;
    if (stageMode === 'pip') {{
      el.style.width = '100%';
      el.style.height = '100%';
      return;
    }}
    const w = stage.clientWidth || window.innerWidth || 1280;
    const h = stage.clientHeight || window.innerHeight || 344;
    if (stageMode === 'fullscreen') {{
      const containW = Math.min(w, h * 16 / 9);
      const containH = containW * 9 / 16;
      el.style.width = containW.toFixed(1) + 'px';
      el.style.height = containH.toFixed(1) + 'px';
      return;
    }}
    const coverW = Math.max(w, h * 16 / 9);
    const coverH = coverW * 9 / 16;
    el.style.width = coverW.toFixed(1) + 'px';
    el.style.height = coverH.toFixed(1) + 'px';
  }}

  window.setStageMode = function(mode) {{
    stageMode = mode === 'pip' ? 'pip' : (mode === 'fullscreen' ? 'fullscreen' : 'hero');
    const stage = document.getElementById('hero-stage');
    if (stage) {{
      stage.className = 'mode-' + stageMode;
    }}
    fitCoverVideo();
  }};

  window.setMuted = function(muted) {{
    isMuted = !!muted;
    if (!isMuted && currentVolume <= 0) {{
      currentVolume = lastNonZeroVolume > 0 ? lastNonZeroVolume : 100;
    }}
    if (player) {{
      try {{
        if (isMuted && typeof player.mute === 'function') {{
          player.mute();
        }} else if (!isMuted && typeof player.unMute === 'function') {{
          if (typeof player.setVolume === 'function') player.setVolume(currentVolume);
          player.unMute();
        }}
      }} catch (_) {{}}
    }}
    syncMuteUi();
  }};

  const SVG_UNMUTED = '<svg viewBox="0 0 24 24" data-state="unmuted"><polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"/><path d="M15.54 8.46a5 5 0 0 1 0 7.07"/><path d="M19.07 4.93a10 10 0 0 1 0 14.14"/></svg>';
  const SVG_MUTED = '<svg viewBox="0 0 24 24" data-state="muted"><polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"/><line x1="22" y1="9" x2="16" y2="15"/><line x1="16" y1="9" x2="22" y2="15"/></svg>';
  const SVG_PAUSE = '<svg viewBox="0 0 24 24"><rect x="6" y="4" width="4" height="16" rx="1"/><rect x="14" y="4" width="4" height="16" rx="1"/></svg>';
  const SVG_PLAY = '<svg viewBox="0 0 24 24"><polygon points="6 4 20 12 6 20 6 4"/></svg>';

  function syncMuteUi() {{
    const effectiveMuted = isMuted || currentVolume <= 0;
    for (const id of ['btn-mute', 'fs-btn-mute']) {{
      const btn = document.getElementById(id);
      if (btn) {{
        btn.className = effectiveMuted ? 'icon-ctrl is-muted' : 'icon-ctrl';
        const label = effectiveMuted ? 'Unmute trailer' : 'Mute trailer';
        btn.setAttribute('aria-label', label);
        btn.setAttribute('title', label);
        btn.innerHTML = effectiveMuted ? SVG_MUTED : SVG_UNMUTED;
      }}
    }}
    const slider = document.getElementById('fs-volume-slider');
    if (slider) {{
      const effectiveVol = effectiveMuted ? 0 : Math.max(0, Math.min(100, currentVolume));
      slider.value = String(effectiveVol);
      slider.style.setProperty('--vol-pct', effectiveVol + '%');
    }}
    const pipBtn = document.getElementById('pip-btn-mute');
    if (pipBtn) pipBtn.textContent = effectiveMuted ? '🔇' : '🔊';
  }}

  function syncPlayUi() {{
    for (const id of ['btn-play', 'fs-btn-play']) {{
      const btn = document.getElementById(id);
      if (btn) {{
        const label = isPaused ? 'Play trailer' : 'Pause trailer';
        btn.setAttribute('aria-label', label);
        btn.setAttribute('title', label);
        btn.innerHTML = isPaused ? SVG_PLAY : SVG_PAUSE;
      }}
    }}
    const pipBtn = document.getElementById('pip-btn-play');
    if (pipBtn) pipBtn.textContent = isPaused ? '▶' : '⏸';
  }}

  function toggleMute() {{
    if (!player) return;
    if (isMuted || currentVolume <= 0) {{
      currentVolume = lastNonZeroVolume > 0 ? lastNonZeroVolume : 100;
      if (typeof player.setVolume === 'function') player.setVolume(currentVolume);
      if (typeof player.unMute === 'function') player.unMute();
      isMuted = false;
      postIpc('unmute');
    }} else {{
      if (currentVolume > 0) lastNonZeroVolume = currentVolume;
      if (typeof player.mute === 'function') player.mute();
      isMuted = true;
      postIpc('mute');
    }}
    syncMuteUi();
  }}

  function togglePlay() {{
    if (!player) return;
    if (isPaused) {{
      player.playVideo();
      isPaused = false;
      postIpc('play');
    }} else {{
      player.pauseVideo();
      isPaused = true;
      postIpc('pause');
    }}
    syncPlayUi();
  }}
  window.togglePlay = togglePlay;

  function seekBy(deltaSeconds) {{
    if (!player || typeof player.seekTo !== 'function') return;
    const current = typeof player.getCurrentTime === 'function' ? (player.getCurrentTime() || 0) : 0;
    const duration = typeof player.getDuration === 'function' ? (player.getDuration() || 0) : 0;
    const target = duration > 0
      ? Math.max(0, Math.min(duration, current + deltaSeconds))
      : Math.max(0, current + deltaSeconds);
    performSeek(target, duration);
  }}

  function updateScrubUi(cur, dur) {{
    const pct = dur > 0 ? Math.min(100, Math.max(0, (cur / dur) * 100)) : 0;
    const fill = document.getElementById('scrub-fill');
    if (fill) fill.style.width = pct.toFixed(2) + '%';
    const fsFill = document.getElementById('fs-scrub-fill');
    if (fsFill) fsFill.style.width = pct.toFixed(2) + '%';
    const pipFill = document.getElementById('pip-scrub-fill');
    if (pipFill) pipFill.style.width = pct.toFixed(2) + '%';
    const formatted = fmtTime(cur) + ' / ' + fmtTime(dur);
    const readout = document.getElementById('time-readout');
    if (readout) readout.textContent = formatted;
    const fsReadout = document.getElementById('fs-time-readout');
    if (fsReadout) fsReadout.textContent = formatted;
  }}

  let veilReason = 'startup';
  let playingSinceMs = 0;
  let bufferingStartedMs = 0;
  let seekStartedMs = 0;
  let sawSeekTransition = false;
  let pendingSeekTarget = null;
  let isScrubbing = false;
  let activeScrubTrack = null;

  function showVeil(reason, fast) {{
    const veil = document.getElementById('video-veil');
    if (!veil) return;
    veilReason = reason;
    veil.style.transition = fast ? 'opacity 70ms ease' : 'opacity 120ms ease';
    veil.style.opacity = '1';
  }}

  function revealVeil() {{
    const veil = document.getElementById('video-veil');
    if (!veil) return;
    veilReason = 'hidden';
    pendingSeekTarget = null;
    veil.style.transition = 'opacity 180ms ease';
    veil.style.opacity = '0';
  }}

  function hardenPlayerIframe(p) {{
    try {{
      const ifr = p && typeof p.getIframe === 'function' ? p.getIframe() : document.getElementById('yt-player');
      if (ifr && ifr.tagName === 'IFRAME') {{
        ifr.setAttribute('tabindex', '-1');
        ifr.setAttribute('aria-hidden', 'true');
        ifr.style.pointerEvents = 'none';
      }}
    }} catch (_) {{}}
  }}

  function fracFromEvent(ev, track) {{
    const rect = track.getBoundingClientRect();
    return Math.min(1, Math.max(0, (ev.clientX - rect.left) / Math.max(1, rect.width)));
  }}

  function performSeek(targetSeconds, dur) {{
    if (!player || typeof player.seekTo !== 'function') return;
    updateScrubUi(targetSeconds, dur);
    pendingSeekTarget = targetSeconds;
    seekStartedMs = Date.now();
    playingSinceMs = 0;
    sawSeekTransition = false;
    showVeil('seek', true);
    player.seekTo(targetSeconds, true);
  }}

  function startScrub(ev, track) {{
    if (!player || typeof player.getDuration !== 'function') return;
    const dur = player.getDuration();
    if (!dur || dur <= 0) return;
    ev.preventDefault();
    isScrubbing = true;
    activeScrubTrack = track;
    try {{
      if (typeof track.setPointerCapture === 'function') {{
        track.setPointerCapture(ev.pointerId);
      }}
    }} catch (_) {{}}
    const targetSeconds = fracFromEvent(ev, track) * dur;
    updateScrubUi(targetSeconds, dur);
    showVeil('seek', true);
  }}

  window.addEventListener('pointermove', (ev) => {{
    if (!isScrubbing || !activeScrubTrack || !player || typeof player.getDuration !== 'function') return;
    const dur = player.getDuration();
    if (!dur || dur <= 0) return;
    const targetSeconds = fracFromEvent(ev, activeScrubTrack) * dur;
    updateScrubUi(targetSeconds, dur);
  }});

  function finishScrub(ev) {{
    if (!isScrubbing || !activeScrubTrack) return;
    const track = activeScrubTrack;
    isScrubbing = false;
    activeScrubTrack = null;
    if (!player || typeof player.getDuration !== 'function') return;
    const dur = player.getDuration();
    if (!dur || dur <= 0) return;
    const targetSeconds = fracFromEvent(ev, track) * dur;
    performSeek(targetSeconds, dur);
  }}

  window.addEventListener('pointerup', finishScrub);
  window.addEventListener('pointercancel', finishScrub);

  function fmtTime(sec) {{
    const s = Math.max(0, Math.floor(sec || 0));
    const m = Math.floor(s / 60);
    const r = s % 60;
    return m + ':' + (r < 10 ? '0' + r : r);
  }}

  setInterval(() => {{
    if (!player || typeof player.getCurrentTime !== 'function' || typeof player.getDuration !== 'function') return;
    if (isScrubbing) return;
    const cur = player.getCurrentTime() || 0;
    const dur = player.getDuration() || 0;
    if (pendingSeekTarget !== null) {{
      const settled = Math.abs(cur - pendingSeekTarget) < 1.5 || (Date.now() - seekStartedMs) > 1200;
      if (!settled) return;
    }}
    updateScrubUi(cur, dur);
  }}, 250);

  setInterval(() => {{
    if (veilReason === 'hidden' || isScrubbing || !player || typeof player.getPlayerState !== 'function') return;
    const state = player.getPlayerState();
    const cur = typeof player.getCurrentTime === 'function' ? (player.getCurrentTime() || 0) : 0;
    const now = Date.now();
    if (veilReason === 'startup') {{
      if (state === 1) {{
        if (!playingSinceMs) playingSinceMs = now;
        if (cur > 0.15 && (now - playingSinceMs) >= 280) {{
          revealVeil();
        }}
      }}
    }} else if (veilReason === 'seek') {{
      if (state === 1) {{
        if (!playingSinceMs) playingSinceMs = now;
        if (sawSeekTransition) {{
          if ((now - playingSinceMs) >= 320) revealVeil();
        }} else if ((pendingSeekTarget !== null && Math.abs(cur - pendingSeekTarget) < 2.0 && (now - seekStartedMs) >= 320) || (now - seekStartedMs) >= 900) {{
          revealVeil();
        }}
      }} else if (state === 2 && (now - seekStartedMs) >= 500) {{
        revealVeil();
      }}
    }} else if (veilReason === 'buffering') {{
      if (state === 1) {{
        if (!playingSinceMs) playingSinceMs = now;
        if ((now - playingSinceMs) >= 250) revealVeil();
      }} else if (state === 2 && (now - bufferingStartedMs) >= 500) {{
        revealVeil();
      }}
    }}
  }}, 40);

  window.onYouTubeIframeAPIReady = function() {{
    player = new YT.Player('yt-player', {{
      videoId: VIDEO_ID,
      playerVars: {{
        autoplay: 1,
        mute: 1,
        controls: 0,
        disablekb: 1,
        fs: 0,
        iv_load_policy: 3,
        modestbranding: 1,
        rel: 0,
        playsinline: 1,
        origin: window.location.origin
      }},
      events: {{
        onReady: function(ev) {{
          hardenPlayerIframe(ev.target);
          fitCoverVideo();
          ev.target.playVideo();
          if (!isMuted) {{
            try {{
              if (typeof ev.target.setVolume === 'function') {{
                ev.target.setVolume(lastNonZeroVolume);
              }}
              ev.target.unMute();
              setTimeout(() => {{
                try {{
                  if (ev.target.getPlayerState() !== 1) {{
                    ev.target.mute();
                    isMuted = true;
                    syncMuteUi();
                    ev.target.playVideo();
                  }}
                }} catch (_) {{}}
              }}, 350);
            }} catch (_) {{
              isMuted = true;
              syncMuteUi();
            }}
          }}
        }},
        onStateChange: function(ev) {{
          if (ev.data === YT.PlayerState.PAUSED) {{
            isPaused = true;
            playingSinceMs = 0;
            syncPlayUi();
          }} else if (ev.data === YT.PlayerState.PLAYING) {{
            isPaused = false;
            playingSinceMs = Date.now();
            if (veilReason === 'seek') sawSeekTransition = true;
            syncPlayUi();
          }} else if (ev.data === YT.PlayerState.BUFFERING) {{
            playingSinceMs = 0;
            bufferingStartedMs = Date.now();
            if (veilReason === 'seek') {{
              sawSeekTransition = true;
            }} else if (veilReason !== 'startup') {{
              showVeil('buffering', false);
            }}
          }} else if (ev.data === YT.PlayerState.ENDED) {{
            const dur = typeof ev.target.getDuration === 'function' ? (ev.target.getDuration() || 0) : 0;
            performSeek(0, dur);
            ev.target.playVideo();
          }}
        }}
      }}
    }});
    hardenPlayerIframe(player);
  }};

  window.addEventListener('resize', fitCoverVideo);
  document.addEventListener('keydown', (e) => {{
    if (e.key === 'Escape') {{
      if (stageMode === 'fullscreen') {{
        postIpc('exit_fullscreen');
      }} else {{
        postIpc('hide');
      }}
    }} else if (stageMode === 'fullscreen' && (e.code === 'Space' || e.key === ' ')) {{
      e.preventDefault();
      if (!e.repeat) {{
        togglePlay();
      }}
    }}
  }});

  const heroStageEl = document.getElementById('hero-stage');
  if (heroStageEl) {{
    heroStageEl.addEventListener('pointerdown', (e) => {{
      stagePointerDownValid = (stageMode === 'fullscreen')
        && !e.target.closest('#fullscreen-controls, #fullscreen-top-bar, #btn-exit-fullscreen, #fs-btn-youtube, button, input');
    }});
    heroStageEl.addEventListener('click', (e) => {{
      if (stageMode !== 'fullscreen' || !stagePointerDownValid) {{
        stagePointerDownValid = false;
        return;
      }}
      stagePointerDownValid = false;
      if (e.target.closest('#fullscreen-controls, #fullscreen-top-bar, button, input')) {{
        return;
      }}
      togglePlay();
    }});
  }}

  function bindFsButton(id, handler) {{
    const el = document.getElementById(id);
    if (!el) return;
    el.addEventListener('click', (e) => {{
      e.stopPropagation();
      handler(e);
      if (e.currentTarget && typeof e.currentTarget.blur === 'function') {{
        e.currentTarget.blur();
      }}
    }});
  }}

  bindFsButton('fs-btn-back5', () => seekBy(-5));
  bindFsButton('fs-btn-play', () => togglePlay());
  bindFsButton('fs-btn-fwd5', () => seekBy(5));
  bindFsButton('fs-btn-mute', () => toggleMute());
  bindFsButton('btn-exit-fullscreen', () => postIpc('exit_fullscreen'));
  bindFsButton('fs-btn-youtube', () => {{
    if (player && typeof player.pauseVideo === 'function') {{
      try {{
        player.pauseVideo();
        isPaused = true;
        syncPlayUi();
      }} catch (_) {{}}
    }}
    postIpc('open_youtube');
  }});

  const volSlider = document.getElementById('fs-volume-slider');
  if (volSlider) {{
    volSlider.addEventListener('pointerdown', (e) => e.stopPropagation());
    volSlider.addEventListener('click', (e) => e.stopPropagation());
    const onVolumeInput = (e) => {{
      e.stopPropagation();
      currentVolume = Number(volSlider.value);
      if (currentVolume <= 0) {{
        currentVolume = 0;
        if (player) {{
          try {{
            if (typeof player.setVolume === 'function') player.setVolume(0);
            if (typeof player.mute === 'function') player.mute();
          }} catch (_) {{}}
        }}
        if (!isMuted) {{
          isMuted = true;
          postIpc('mute');
        }}
      }} else {{
        lastNonZeroVolume = currentVolume;
        if (player) {{
          try {{
            if (typeof player.setVolume === 'function') player.setVolume(currentVolume);
            if (isMuted && typeof player.unMute === 'function') player.unMute();
          }} catch (_) {{}}
        }}
        if (isMuted) {{
          isMuted = false;
          postIpc('unmute');
        }}
      }}
      syncMuteUi();
    }};
    volSlider.addEventListener('input', onVolumeInput);
    volSlider.addEventListener('change', onVolumeInput);
  }}

  fitCoverVideo();
  syncMuteUi();
  syncPlayUi();
  requestAnimationFrame(() => requestAnimationFrame(() => postIpc('ready')));
</script>
<script src="https://www.youtube.com/iframe_api"></script>
</body>
</html>"##
    )
}

fn ensure_embed_server() -> Result<u16, String> {
    EMBED_SERVER_PORT
        .get_or_init(|| {
            let listener = TcpListener::bind("127.0.0.1:0")
                .map_err(|e| format!("Failed to bind local trailer embed server: {e}"))?;
            let port = listener
                .local_addr()
                .map_err(|e| format!("Failed to read embed server port: {e}"))?
                .port();

            std::thread::Builder::new()
                .name("cinevault-trailer-embed".to_string())
                .spawn(move || {
                    for stream in listener.incoming().flatten() {
                        handle_embed_connection(stream);
                    }
                })
                .map_err(|e| format!("Failed to spawn trailer embed server thread: {e}"))?;

            Ok(port)
        })
        .clone()
}

fn handle_embed_connection(mut stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    });

    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() {
        return;
    }
    // Drain request headers until blank line so the client receives a clean response.
    let mut header_line = String::new();
    loop {
        header_line.clear();
        match reader.read_line(&mut header_line) {
            Ok(0) | Err(_) => break,
            Ok(_) if header_line == "\r\n" || header_line == "\n" => break,
            Ok(_) => {}
        }
    }

    let target = request_line.split_whitespace().nth(1).unwrap_or("");
    if let Some(stage_id) = parse_poster_stage_id(target) {
        if let Some(meta) = get_hero_stage(stage_id) {
            if let Some(ref disk_path) = meta.poster_disk_path {
                if let Ok(bytes) = std::fs::read(disk_path) {
                    let mime = match disk_path
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|s| s.to_ascii_lowercase())
                        .as_deref()
                    {
                        Some("png") => "image/png",
                        Some("webp") => "image/webp",
                        _ => "image/jpeg",
                    };
                    let header = format!(
                        "HTTP/1.1 200 OK\r\n\
Content-Type: {mime}\r\n\
Cache-Control: max-age=3600\r\n\
Content-Length: {}\r\n\
Connection: close\r\n\
\r\n",
                        bytes.len()
                    );
                    let _ = stream.write_all(header.as_bytes());
                    let _ = stream.write_all(&bytes);
                    let _ = stream.flush();
                    return;
                }
            }
        }
        let _ = stream.write_all(
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
        let _ = stream.flush();
        return;
    }

    if let Some((vid, mode, stage_id)) = parse_embed_target_params(target) {
        let meta = stage_id.and_then(get_hero_stage);
        let html = build_embed_html_with_stage(
            vid,
            mode,
            stage_id,
            meta.as_ref(),
            is_session_muted(),
        );
        let resp = format!(
            "HTTP/1.1 200 OK\r\n\
Content-Type: text/html; charset=utf-8\r\n\
Referrer-Policy: strict-origin-when-cross-origin\r\n\
Cache-Control: no-store\r\n\
Content-Length: {}\r\n\
Connection: close\r\n\
\r\n{}",
            html.len(),
            html
        );
        let _ = stream.write_all(resp.as_bytes());
    } else {
        let _ = stream.write_all(
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
    }
    let _ = stream.flush();
}

fn parse_embed_target_params(target: &str) -> Option<(&str, &str, Option<&str>)> {
    let (path, query) = target.split_once('?')?;
    if path != "/embed" {
        return None;
    }
    let mut video_id: Option<&str> = None;
    let mut mode = "hero";
    let mut stage_id: Option<&str> = None;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            match k {
                "v" if is_valid_youtube_id(v) => video_id = Some(v),
                "mode" if matches!(v, "hero" | "pip" | "fullscreen") => mode = v,
                "stage" if !v.is_empty() && v.bytes().all(|b| b.is_ascii_alphanumeric()) => {
                    stage_id = Some(v)
                }
                _ => {}
            }
        }
    }
    video_id.map(|v| (v, mode, stage_id))
}

fn parse_poster_stage_id(target: &str) -> Option<&str> {
    let (path, query) = target.split_once('?')?;
    if path != "/poster" {
        return None;
    }
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == "stage" && !v.is_empty() && v.bytes().all(|b| b.is_ascii_alphanumeric()) {
                return Some(v);
            }
        }
    }
    None
}

fn to_wry_rect(rect: egui::Rect, pixels_per_point: f32) -> wry::Rect {
    let scale = pixels_per_point.max(0.5);
    let x = (rect.min.x * scale).round() as i32;
    let y = (rect.min.y * scale).round() as i32;
    let width = (rect.width() * scale).round().max(1.0) as u32;
    let height = (rect.height() * scale).round().max(1.0) as u32;
    wry::Rect {
        position: wry::dpi::Position::Physical(wry::dpi::PhysicalPosition::new(x, y)),
        size: wry::dpi::Size::Physical(wry::dpi::PhysicalSize::new(width, height)),
    }
}

fn rects_close(a: egui::Rect, b: egui::Rect) -> bool {
    (a.min.x - b.min.x).abs() < 0.5
        && (a.min.y - b.min.y).abs() < 0.5
        && (a.max.x - b.max.x).abs() < 0.5
        && (a.max.y - b.max.y).abs() < 0.5
}

/// Manages an embedded Edge WebView2 child view playing a YouTube trailer inline.
pub struct InlineTrailerPlayer {
    video_id: String,
    stage_id: String,
    webview: wry::WebView,
    ipc_rx: mpsc::Receiver<TrailerIpcEvent>,
    is_ready: Arc<AtomicBool>,
    created_at: Instant,
    last_bounds: Cell<Option<egui::Rect>>,
    last_visible: Cell<bool>,
    last_mode: RefCell<String>,
}

impl Drop for InlineTrailerPlayer {
    fn drop(&mut self) {
        unregister_hero_stage(&self.stage_id);
    }
}

impl InlineTrailerPlayer {
    /// Creates an embedded child WebView inside `frame` positioned at `rect` (logical points).
    /// Starts hidden (`.with_visible(false)`) until the first HTML/CSS paint signals `"ready"`
    /// (or a 350 ms safety fallback expires) so WebView2 never flashes white on mount.
    pub fn open(
        frame: &eframe::Frame,
        ctx: &egui::Context,
        video_id: &str,
        meta: HeroStageMeta,
        initial_mode: &str,
        rect: egui::Rect,
        pixels_per_point: f32,
    ) -> Result<Self, String> {
        if !is_valid_youtube_id(video_id) {
            return Err("Invalid YouTube video ID".to_string());
        }

        let port = ensure_embed_server()?;
        let stage_id = register_hero_stage(meta);
        let mode_norm = match initial_mode {
            "pip" => "pip",
            "fullscreen" => "fullscreen",
            _ => "hero",
        };
        let embed_url = format!(
            "http://127.0.0.1:{port}/embed?v={video_id}&mode={mode_norm}&stage={stage_id}"
        );

        let data_dir = crate::config::resolve_base_dir().join("webview2");
        let _ = std::fs::create_dir_all(&data_dir);
        let mut web_context = wry::WebContext::new(Some(data_dir));

        let valid_rect = rect.is_finite() && rect.width() >= 40.0 && rect.height() >= 40.0;
        let safe_rect = if valid_rect {
            rect
        } else {
            egui::Rect::from_min_size(rect.min, egui::vec2(40.0, 40.0))
        };

        let (ipc_tx, ipc_rx) = mpsc::channel();
        let is_ready = Arc::new(AtomicBool::new(false));
        let is_ready_ipc = Arc::clone(&is_ready);
        let ctx_clone = ctx.clone();

        let webview = wry::WebViewBuilder::new_with_web_context(&mut web_context)
            .with_url(&embed_url)
            .with_background_color((8, 10, 15, 255))
            .with_bounds(to_wry_rect(safe_rect, pixels_per_point))
            .with_visible(false)
            .with_ipc_handler(move |req| {
                if let Some(ev) = TrailerIpcEvent::parse(req.body()) {
                    if matches!(ev, TrailerIpcEvent::Ready) {
                        is_ready_ipc.store(true, Ordering::Release);
                    } else {
                        let _ = ipc_tx.send(ev);
                    }
                    ctx_clone.request_repaint();
                }
            })
            .build_as_child(frame)
            .map_err(|e| {
                unregister_hero_stage(&stage_id);
                format!("WebView2 child creation failed: {e}")
            })?;

        Ok(Self {
            video_id: video_id.to_string(),
            stage_id,
            webview,
            ipc_rx,
            is_ready,
            created_at: Instant::now(),
            last_bounds: Cell::new(Some(safe_rect)),
            last_visible: Cell::new(false),
            last_mode: RefCell::new(mode_norm.to_string()),
        })
    }

    pub fn video_id(&self) -> &str {
        &self.video_id
    }

    /// Returns `true` once the first HTML/CSS paint signaled `"ready"` or 350 ms elapsed.
    pub fn is_reveal_ready(&self) -> bool {
        self.is_ready.load(Ordering::Acquire)
            || self.created_at.elapsed() >= Duration::from_millis(350)
    }

    /// Switches the loopback HUD between `"hero"`, `"pip"`, and `"fullscreen"`.
    pub fn set_stage_mode(&self, mode: &str) {
        let mode_norm = match mode {
            "pip" => "pip",
            "fullscreen" => "fullscreen",
            _ => "hero",
        };
        if self.last_mode.borrow().as_str() == mode_norm {
            return;
        }
        let script = format!("window.setStageMode && window.setStageMode('{mode_norm}');");
        if self.webview.evaluate_script(&script).is_ok() {
            *self.last_mode.borrow_mut() = mode_norm.to_string();
        }
        if mode_norm == "fullscreen" {
            let _ = self.webview.focus();
        }
    }

    /// Toggles play/pause inside the embedded YouTube player (host-window Spacebar fallback).
    pub fn toggle_play(&self) {
        let _ = self
            .webview
            .evaluate_script("window.togglePlay && window.togglePlay();");
    }

    /// Synchronizes mute/unmute state inside the live embedded YouTube player.
    pub fn set_muted(&self, muted: bool) {
        let script = format!(
            "window.setMuted && window.setMuted({});",
            if muted { "true" } else { "false" }
        );
        let _ = self.webview.evaluate_script(&script);
    }

    /// Drains any pending IPC UI actions emitted by the HTML/JS HUD controls.
    pub fn drain_ipc_events(&self) -> Vec<TrailerIpcEvent> {
        let mut events = Vec::new();
        while let Ok(ev) = self.ipc_rx.try_recv() {
            events.push(ev);
        }
        events
    }

    /// Synchronizes the child WebView bounds with the responsive egui viewport rectangle.
    /// Keeps the WebView hidden until `is_ready` (or 350 ms fallback) and whenever width or height is under 40 logical pixels.
    pub fn update_bounds(&self, rect: egui::Rect, pixels_per_point: f32) {
        if !rect.is_finite() || rect.width() < 40.0 || rect.height() < 40.0 {
            self.set_visible(false);
            return;
        }
        if !self.last_bounds.get().is_some_and(|prev| rects_close(prev, rect)) {
            if self
                .webview
                .set_bounds(to_wry_rect(rect, pixels_per_point))
                .is_ok()
            {
                self.last_bounds.set(Some(rect));
            }
        }
        self.set_visible(self.is_reveal_ready());
    }

    /// Shows or hides the child WebView (used when scrolled outside the central clip region).
    pub fn set_visible(&self, visible: bool) {
        if self.last_visible.get() == visible {
            return;
        }
        if self.webview.set_visible(visible).is_ok() {
            self.last_visible.set(visible);
        }
    }

    /// Closes and drops the embedded child WebView immediately.
    pub fn close(self) {
        drop(self);
    }
}

#[cfg(all(target_os = "windows", not(target_env = "msvc")))]
mod webview2_embedded_loader {
    use core::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::PathBuf;
    use std::sync::OnceLock;

    const E_FAIL: i32 = 0x8000_4005u32 as i32;
    static WEBVIEW2_LOADER_BYTES: &[u8] =
        include_bytes!(concat!(env!("OUT_DIR"), "/WebView2Loader.dll"));
    static LOADED_MODULE: OnceLock<isize> = OnceLock::new();

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryW(lp_lib_file_name: *const u16) -> isize;
        fn GetProcAddress(h_module: isize, lp_proc_name: *const u8) -> *const c_void;
    }

    fn loader_cache_path() -> PathBuf {
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .map(|p| p.join("CineVault").join("runtime"))
            .unwrap_or_else(|| std::env::temp_dir().join("cinevault_runtime"));
        base.join(format!("WebView2Loader_{}.dll", WEBVIEW2_LOADER_BYTES.len()))
    }

    fn ensure_loader_module() -> isize {
        *LOADED_MODULE.get_or_init(|| {
            let path = loader_cache_path();
            let needs_write = match std::fs::metadata(&path) {
                Ok(meta) => meta.len() != WEBVIEW2_LOADER_BYTES.len() as u64,
                Err(_) => true,
            };
            if needs_write {
                if let Some(parent) = path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let tmp = path.with_extension("tmp");
                if std::fs::write(&tmp, WEBVIEW2_LOADER_BYTES).is_ok() {
                    if std::fs::rename(&tmp, &path).is_err() {
                        let _ = std::fs::write(&path, WEBVIEW2_LOADER_BYTES);
                        let _ = std::fs::remove_file(&tmp);
                    }
                }
            }

            let wide: Vec<u16> = path
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            unsafe { LoadLibraryW(wide.as_ptr()) }
        })
    }

    unsafe fn resolve_proc<T>(name: &'static [u8]) -> Option<T> {
        let hmod = ensure_loader_module();
        if hmod == 0 {
            return None;
        }
        let proc_ptr = unsafe { GetProcAddress(hmod, name.as_ptr()) };
        if proc_ptr.is_null() {
            return None;
        }
        Some(unsafe { std::mem::transmute_copy(&proc_ptr) })
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "system" fn CompareBrowserVersions(
        version1: *const u16,
        version2: *const u16,
        result: *mut i32,
    ) -> i32 {
        type FnType = unsafe extern "system" fn(*const u16, *const u16, *mut i32) -> i32;
        match unsafe { resolve_proc::<FnType>(b"CompareBrowserVersions\0") } {
            Some(f) => unsafe { f(version1, version2, result) },
            None => E_FAIL,
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "system" fn CreateCoreWebView2Environment(
        environment_created_handler: *mut c_void,
    ) -> i32 {
        type FnType = unsafe extern "system" fn(*mut c_void) -> i32;
        match unsafe { resolve_proc::<FnType>(b"CreateCoreWebView2Environment\0") } {
            Some(f) => unsafe { f(environment_created_handler) },
            None => E_FAIL,
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "system" fn CreateCoreWebView2EnvironmentWithOptions(
        browser_executable_folder: *const u16,
        user_data_folder: *const u16,
        environment_options: *mut c_void,
        environment_created_handler: *mut c_void,
    ) -> i32 {
        type FnType = unsafe extern "system" fn(
            *const u16,
            *const u16,
            *mut c_void,
            *mut c_void,
        ) -> i32;
        match unsafe { resolve_proc::<FnType>(b"CreateCoreWebView2EnvironmentWithOptions\0") } {
            Some(f) => unsafe {
                f(
                    browser_executable_folder,
                    user_data_folder,
                    environment_options,
                    environment_created_handler,
                )
            },
            None => E_FAIL,
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "system" fn GetAvailableCoreWebView2BrowserVersionString(
        browser_executable_folder: *const u16,
        version_info: *mut *mut u16,
    ) -> i32 {
        type FnType = unsafe extern "system" fn(*const u16, *mut *mut u16) -> i32;
        match unsafe {
            resolve_proc::<FnType>(b"GetAvailableCoreWebView2BrowserVersionString\0")
        } {
            Some(f) => unsafe { f(browser_executable_folder, version_info) },
            None => E_FAIL,
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "system" fn GetAvailableCoreWebView2BrowserVersionStringWithOptions(
        browser_executable_folder: *const u16,
        environment_options: *mut c_void,
        version_info: *mut *mut u16,
    ) -> i32 {
        type FnType =
            unsafe extern "system" fn(*const u16, *mut c_void, *mut *mut u16) -> i32;
        match unsafe {
            resolve_proc::<FnType>(b"GetAvailableCoreWebView2BrowserVersionStringWithOptions\0")
        } {
            Some(f) => unsafe {
                f(browser_executable_folder, environment_options, version_info)
            },
            None => E_FAIL,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_youtube_video_id_parses_standard_watch_short_and_embed_urls() {
        assert_eq!(
            extract_youtube_video_id("https://www.youtube.com/watch?v=dQw4w9WgXcQ"),
            Some("dQw4w9WgXcQ".to_string())
        );
        assert_eq!(
            extract_youtube_video_id("https://www.youtube.com/watch?feature=share&v=abc_DEF-123&t=42"),
            Some("abc_DEF-123".to_string())
        );
        assert_eq!(
            extract_youtube_video_id("https://youtu.be/dQw4w9WgXcQ?si=test123"),
            Some("dQw4w9WgXcQ".to_string())
        );
        assert_eq!(
            extract_youtube_video_id("https://www.youtube.com/embed/dQw4w9WgXcQ?autoplay=1"),
            Some("dQw4w9WgXcQ".to_string())
        );
        assert_eq!(
            extract_youtube_video_id("https://www.youtube-nocookie.com/embed/9bZkp7q19f0"),
            Some("9bZkp7q19f0".to_string())
        );
    }

    #[test]
    fn extract_youtube_video_id_rejects_search_and_invalid_urls() {
        assert_eq!(
            extract_youtube_video_id("https://www.youtube.com/results?search_query=whalefall+trailer"),
            None
        );
        assert_eq!(
            extract_youtube_video_id("https://www.youtube.com/watch?v=short"),
            None
        );
        assert_eq!(
            extract_youtube_video_id("https://vimeo.com/123456789"),
            None
        );
        assert_eq!(extract_youtube_video_id(""), None);
    }

    #[test]
    fn playable_trailer_video_id_accepts_only_valid_youtube_videos() {
        let mut item = crate::models::MediaItem {
            imdb_id: "tt0988824".to_string(),
            tmdb_id: 0,
            media_type: "tv".to_string(),
            is_anime: true,
            title: "Naruto: Shippuden".to_string(),
            original_title: String::new(),
            tagline: String::new(),
            overview: String::new(),
            release_year: "2007".to_string(),
            poster_path: String::new(),
            backdrop_path: String::new(),
            imdb_rating: 8.7,
            tmdb_rating: 0.0,
            data_source: "IMDb".to_string(),
            genres: Vec::new(),
            runtime: 24,
            total_seasons: 21,
            total_episodes: 500,
            season_episode_counts: Vec::new(),
            season_episode_runtimes: Vec::new(),
            cast: Vec::new(),
            trailer_url: Some("https://www.youtube.com/watch?v=dQw4w9WgXcQ".to_string()),
            watch_providers: None,
            rotten_tomatoes: None,
            metacritic_score: None,
        };
        // Anime -> never supports or returns a playable trailer ID
        assert!(!supports_inline_trailer(&item));
        assert_eq!(playable_trailer_video_id(&item), None);

        // Web Series -> never supports or returns a playable trailer ID
        item.is_anime = false;
        item.media_type = "tv".to_string();
        assert!(!supports_inline_trailer(&item));
        assert_eq!(playable_trailer_video_id(&item), None);

        // Movie -> supports trailers and validates YouTube watch/short/embed IDs strictly
        item.media_type = "movie".to_string();
        assert!(supports_inline_trailer(&item));
        assert_eq!(
            playable_trailer_video_id(&item).as_deref(),
            Some("dQw4w9WgXcQ")
        );

        item.trailer_url = None;
        assert_eq!(playable_trailer_video_id(&item), None);

        item.trailer_url = Some("   ".to_string());
        assert_eq!(playable_trailer_video_id(&item), None);

        item.trailer_url = Some("https://www.youtube.com/results?search_query=naruto+trailer".to_string());
        assert_eq!(playable_trailer_video_id(&item), None);
    }

    #[test]
    fn local_loopback_embed_server_serves_iframe_with_referrer_policy() {
        let port = ensure_embed_server().expect("loopback server should bind");
        let stage_id = register_hero_stage(HeroStageMeta {
            title: "Whalefall".to_string(),
            tagline: "One breath away.".to_string(),
            category_label: "MOVIE".to_string(),
            category_bg_hex: "#1E3A8A".to_string(),
            category_fg_hex: "#93C5FD".to_string(),
            release_year: "2026".to_string(),
            rating_label: Some("★ 7.4 IMDb".to_string()),
            rotten_tomatoes: Some("88%".to_string()),
            duration_parts: vec!["1h 54m".to_string()],
            genres: vec!["Thriller".to_string()],
            overview: "A scuba diver searches for his father's remains.".to_string(),
            ..Default::default()
        });

        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect loopback");
        let req = format!(
            "GET /embed?v=dQw4w9WgXcQ&mode=hero&stage={stage_id} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"
        );
        stream.write_all(req.as_bytes()).unwrap();
        let mut response = String::new();
        std::io::Read::read_to_string(&mut stream, &mut response).unwrap();
        unregister_hero_stage(&stage_id);

        assert!(response.starts_with("HTTP/1.1 200 OK"));
        assert!(response.contains("Referrer-Policy: strict-origin-when-cross-origin"));
        assert!(response.contains("https://www.youtube.com/iframe_api"));
        assert!(response.contains("dQw4w9WgXcQ"));
        assert!(response.contains("Whalefall"));
        assert!(response.contains("One breath away."));
        assert!(response.contains("window.setStageMode"));
        assert!(response.contains("linear-gradient(90deg, rgba(8,10,15,0.92)"));
        assert!(response.contains("background: #080A0F;"));
        assert!(response.contains("requestAnimationFrame(() => requestAnimationFrame(() => postIpc('ready')))"));
        assert!(response.contains(".icon-ctrl"));
        assert!(response.contains("border-radius: 50%"));
        assert!(response.contains("aria-label=\"Unmute trailer\""));
        assert!(response.contains("aria-label=\"Pause trailer\""));
        assert!(response.contains("aria-label=\"Dock to Mini Player\""));
        assert!(response.contains("aria-label=\"Hide background video\""));
        assert!(response.contains("id=\"btn-fullscreen\""));
        assert!(response.contains("postIpc('fullscreen')"));
        assert!(response.contains("id=\"btn-exit-fullscreen\""));
        assert!(response.contains("postIpc('exit_fullscreen')"));
        assert!(response.contains("✕ Exit Fullscreen"));
        assert!(response.contains("id=\"fs-btn-back5\""));
        assert!(response.contains("id=\"fs-btn-fwd5\""));
        assert!(response.contains("id=\"fs-volume-slider\""));
        assert!(response.contains("id=\"fs-btn-youtube\""));
        assert!(response.contains("postIpc('open_youtube')"));
        assert!(response.contains("seekBy("));
        assert!(response.contains("object-fit: contain"));
        assert!(!response.contains("🔊 Unmute"));
        assert!(!response.contains("⏸ Pause"));
        assert!(!response.contains("playlist: VIDEO_ID"));
        assert!(response.contains("controls: 0,"));
        assert!(response.contains("id=\"video-veil\""));
        assert!(response.contains("#video-veil"));
        assert!(response.contains("tabindex=\"-1\""));
        assert!(response.contains("aria-hidden=\"true\""));
        assert!(response.contains("YT.PlayerState.ENDED"));
        assert!(response.contains("startScrub"));
    }

    #[test]
    fn mute_button_svg_polarity_matches_muted_and_unmuted_states() {
        let muted_html = build_embed_html_with_stage("dQw4w9WgXcQ", "hero", None, None, true);
        assert!(muted_html.contains("id=\"btn-mute\" class=\"icon-ctrl is-muted\""));
        assert!(muted_html.contains("data-state=\"muted\""));
        assert!(muted_html.contains("aria-label=\"Unmute trailer\""));

        let unmuted_html = build_embed_html_with_stage("dQw4w9WgXcQ", "hero", None, None, false);
        assert!(unmuted_html.contains("id=\"btn-mute\" class=\"icon-ctrl\""));
        assert!(unmuted_html.contains("data-state=\"unmuted\""));
        assert!(unmuted_html.contains("aria-label=\"Mute trailer\""));
    }

    #[test]
    fn ipc_event_parsing_and_session_mute_persist() {
        assert_eq!(TrailerIpcEvent::parse("ready"), Some(TrailerIpcEvent::Ready));
        assert_eq!(TrailerIpcEvent::parse("unmute"), Some(TrailerIpcEvent::Unmute));
        assert_eq!(TrailerIpcEvent::parse("mute"), Some(TrailerIpcEvent::Mute));
        assert_eq!(TrailerIpcEvent::parse("pip"), Some(TrailerIpcEvent::Pip));
        assert_eq!(TrailerIpcEvent::parse("hide"), Some(TrailerIpcEvent::Hide));
        assert_eq!(
            TrailerIpcEvent::parse("fullscreen"),
            Some(TrailerIpcEvent::Fullscreen)
        );
        assert_eq!(
            TrailerIpcEvent::parse("exit_fullscreen"),
            Some(TrailerIpcEvent::ExitFullscreen)
        );
        assert_eq!(TrailerIpcEvent::parse("unknown"), None);

        set_session_muted(false);
        assert!(!is_session_muted());
        set_session_muted(true);
        assert!(is_session_muted());
    }

    #[test]
    fn local_loopback_poster_route_serves_disk_cached_image_with_cache_control() {
        let port = ensure_embed_server().expect("loopback server should bind");
        let tmp_poster = std::env::temp_dir().join("cinevault_loopback_poster_test.jpg");
        let payload = b"\xff\xd8\xff\xe0TEST_JPEG_BYTES";
        std::fs::write(&tmp_poster, payload).unwrap();

        let stage_id = register_hero_stage(HeroStageMeta {
            title: "Poster Cache Test".to_string(),
            poster_disk_path: Some(tmp_poster.clone()),
            ..Default::default()
        });

        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect loopback");
        let req = format!("GET /poster?stage={stage_id} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
        stream.write_all(req.as_bytes()).unwrap();
        let mut response = Vec::new();
        std::io::Read::read_to_end(&mut stream, &mut response).unwrap();

        unregister_hero_stage(&stage_id);
        let _ = std::fs::remove_file(&tmp_poster);

        let split_marker = b"\r\n\r\n";
        let pos = response
            .windows(split_marker.len())
            .position(|w| w == split_marker)
            .expect("HTTP header separator");
        let header = String::from_utf8_lossy(&response[..pos]);
        let body = &response[pos + split_marker.len()..];

        assert!(header.starts_with("HTTP/1.1 200 OK"));
        assert!(header.contains("Content-Type: image/jpeg"));
        assert!(header.contains("Cache-Control: max-age=3600"));
        assert_eq!(body, payload);
    }

    #[cfg(all(target_os = "windows", not(target_env = "msvc")))]
    #[test]
    fn embedded_webview2_loader_resolves_and_compares_versions() {
        let v1: Vec<u16> = "1.0.0\0".encode_utf16().collect();
        let v2: Vec<u16> = "1.0.1\0".encode_utf16().collect();
        let mut cmp: i32 = 0;
        let hr = unsafe {
            webview2_embedded_loader::CompareBrowserVersions(v1.as_ptr(), v2.as_ptr(), &mut cmp)
        };
        assert_eq!(hr, 0);
        assert_eq!(cmp, -1);
    }

    #[test]
    fn extract_first_video_id_from_youtube_search_html_parses_video_renderer_and_fallback() {
        let html_with_renderer = r#"
            <html><body><script>var ytInitialData = {
                "contents": {
                    "twoColumnSearchResultsRenderer": {
                        "itemSectionRenderer": {
                            "contents": [
                                {"promotedSparklesWebRenderer":{"videoId":"bad"}},
                                {"videoRenderer":{"videoId":"dQw4w9WgXcQ","title":{"runs":[{"text":"Official Trailer"}]}}}
                            ]
                        }
                    }
                }
            };</script></body></html>
        "#;
        assert_eq!(
            extract_first_video_id_from_youtube_search_html(html_with_renderer).as_deref(),
            Some("dQw4w9WgXcQ")
        );

        let fallback_html = r#"{"trackingParams":"x","videoId":"too_short","videoId":"9bZkp7q19f0"}"#;
        assert_eq!(
            extract_first_video_id_from_youtube_search_html(fallback_html).as_deref(),
            Some("9bZkp7q19f0")
        );

        assert_eq!(extract_first_video_id_from_youtube_search_html("no video here"), None);
    }
}
