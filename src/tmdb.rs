use crate::media_service::{format_reqwest_error, resilient_client_builder, send_with_retry};
use crate::models::{
    CastMember, MediaCategory, MediaGenre, MediaItem, PaginatedResults, WatchProvider,
    WatchProvidersResult,
};
use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderValue, ACCEPT};
use serde_json::Value;
use std::sync::Once;

const TMDB_BASE_URL: &str = "https://api.themoviedb.org/3";
static CRYPTO_INIT: Once = Once::new();

pub fn install_rustls_provider() {
    CRYPTO_INIT.call_once(|| {
        // Use `ring` to avoid heavy CMake/NASM `aws-lc-sys` builds on Windows.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthMode<'a> {
    Bearer(&'a str),
    ApiKey(&'a str),
}

pub fn classify_auth(api_key: &str) -> AuthMode<'_> {
    let trimmed = api_key.trim();
    if trimmed.contains('.') && trimmed.len() > 60 {
        AuthMode::Bearer(trimmed)
    } else {
        AuthMode::ApiKey(trimmed)
    }
}

pub fn detect_is_anime(
    genre_ids: &[i64],
    origin_countries: &[String],
    production_countries: &[String],
    original_language: &str,
) -> bool {
    let has_animation_genre = genre_ids.contains(&16);
    if !has_animation_genre {
        return false;
    }

    let is_jp_origin = origin_countries
        .iter()
        .any(|c| c.eq_ignore_ascii_case("JP"));
    let is_jp_prod = production_countries
        .iter()
        .any(|c| c.eq_ignore_ascii_case("JP"));
    let is_ja_lang = original_language.eq_ignore_ascii_case("ja");

    is_jp_origin || is_jp_prod || is_ja_lang
}

#[derive(Clone)]
pub struct TmdbClient {
    http: reqwest::Client,
}

impl TmdbClient {
    pub fn new() -> Result<Self, String> {
        install_rustls_provider();

        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));

        let http = resilient_client_builder()
            .default_headers(headers)
            .user_agent("CineVault-Rust/0.1")
            .build()
            .map_err(|e| format!("Failed to initialize HTTP client: {e}"))?;

        Ok(Self { http })
    }

    async fn get_json(
        &self,
        api_key: &str,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<Value, String> {
        let trimmed_key = api_key.trim();
        if trimmed_key.is_empty() {
            return Err("TMDB API key is not configured. Open Settings to add your key.".to_string());
        }

        let url = format!("{TMDB_BASE_URL}{path}");
        let resp = send_with_retry(|| {
            let mut req = self.http.get(&url).query(query);
            match classify_auth(trimmed_key) {
                AuthMode::Bearer(token) => {
                    req = req.header(AUTHORIZATION, format!("Bearer {token}"));
                }
                AuthMode::ApiKey(key) => {
                    req = req.query(&[("api_key", key)]);
                }
            }
            req
        })
        .await?;
        let status = resp.status();

        if !status.is_success() {
            let body_msg = resp
                .json::<Value>()
                .await
                .ok()
                .and_then(|v| {
                    v.get("status_message")
                        .and_then(|s| s.as_str())
                        .map(str::to_string)
                })
                .unwrap_or_else(|| status.canonical_reason().unwrap_or("Request failed").to_string());

            if status.as_u16() == 401 {
                return Err(format!("TMDB authentication failed (401): {body_msg}"));
            }
            return Err(format!("TMDB API error ({}): {body_msg}", status.as_u16()));
        }

        resp.json::<Value>().await.map_err(|e| {
            if e.is_timeout() || e.is_connect() || e.is_request() {
                format_reqwest_error(&e)
            } else {
                format!("Failed to parse TMDB JSON response: {e}")
            }
        })
    }

    #[allow(dead_code)]
    pub async fn discover(
        &self,
        api_key: &str,
        category: MediaCategory,
        page: u32,
    ) -> Result<PaginatedResults, String> {
        self.discover_with_genre(api_key, category, MediaGenre::All, page)
            .await
    }

    pub async fn discover_with_genre(
        &self,
        api_key: &str,
        category: MediaCategory,
        genre: MediaGenre,
        page: u32,
    ) -> Result<PaginatedResults, String> {
        let page_str = page.max(1).to_string();
        match category {
            MediaCategory::All => {
                if genre == MediaGenre::All {
                    let val = self
                        .get_json(api_key, "/trending/all/week", &[("page", page_str)])
                        .await?;
                    parse_paginated_list(&val, None, false)
                } else {
                    let mut m_params = vec![
                        ("sort_by", "popularity.desc".to_string()),
                        ("page", page_str.clone()),
                    ];
                    if let Some(gid) = genre.tmdb_movie_id() {
                        m_params.push(("with_genres", gid.to_string()));
                    }
                    let mut tv_params = vec![
                        ("sort_by", "popularity.desc".to_string()),
                        ("page", page_str),
                    ];
                    if let Some(gid) = genre.tmdb_tv_id() {
                        tv_params.push(("with_genres", gid.to_string()));
                    }
                    let m_res = self.get_json(api_key, "/discover/movie", &m_params).await;
                    let tv_res = self.get_json(api_key, "/discover/tv", &tv_params).await;
                    let m_parsed = m_res
                        .and_then(|v| parse_paginated_list(&v, Some("movie"), false))
                        .unwrap_or(PaginatedResults {
                            items: Vec::new(),
                            page: page.max(1),
                            total_pages: 1,
                        });
                    let tv_parsed = tv_res
                        .and_then(|v| parse_paginated_list(&v, Some("tv"), false))
                        .unwrap_or(PaginatedResults {
                            items: Vec::new(),
                            page: page.max(1),
                            total_pages: 1,
                        });
                    let mut items = Vec::new();
                    let max_len = m_parsed.items.len().max(tv_parsed.items.len());
                    for i in 0..max_len {
                        if let Some(m) = m_parsed.items.get(i) {
                            items.push(m.clone());
                        }
                        if let Some(t) = tv_parsed.items.get(i) {
                            items.push(t.clone());
                        }
                    }
                    Ok(PaginatedResults {
                        items,
                        page: page.max(1),
                        total_pages: m_parsed.total_pages.max(tv_parsed.total_pages),
                    })
                }
            }
            MediaCategory::Movies => {
                let mut params = vec![
                    ("sort_by", "popularity.desc".to_string()),
                    ("page", page_str),
                ];
                if let Some(gid) = genre.tmdb_movie_id() {
                    params.push(("with_genres", gid.to_string()));
                }
                let val = self.get_json(api_key, "/discover/movie", &params).await?;
                parse_paginated_list(&val, Some("movie"), false)
            }
            MediaCategory::WebSeries => {
                let mut params = vec![
                    ("sort_by", "popularity.desc".to_string()),
                    ("page", page_str),
                ];
                if let Some(gid) = genre.tmdb_tv_id() {
                    params.push(("with_genres", gid.to_string()));
                }
                let val = self.get_json(api_key, "/discover/tv", &params).await?;
                let mut res = parse_paginated_list(&val, Some("tv"), false)?;
                res.items.retain(|item| !item.is_anime);
                Ok(res)
            }
            MediaCategory::Anime => {
                let with_genres = match genre.tmdb_tv_id() {
                    Some(gid) if gid != 16 => format!("16,{gid}"),
                    _ => "16".to_string(),
                };
                let val = self
                    .get_json(
                        api_key,
                        "/discover/tv",
                        &[
                            ("with_genres", with_genres),
                            ("with_origin_country", "JP".to_string()),
                            ("sort_by", "popularity.desc".to_string()),
                            ("page", page_str),
                        ],
                    )
                    .await?;
                let mut res = parse_paginated_list(&val, Some("tv"), false)?;
                for item in &mut res.items {
                    item.is_anime = true;
                }
                Ok(res)
            }
        }
    }

    pub async fn search(
        &self,
        api_key: &str,
        query: &str,
        category: MediaCategory,
        page: u32,
    ) -> Result<PaginatedResults, String> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(PaginatedResults {
                items: Vec::new(),
                page: 1,
                total_pages: 1,
            });
        }

        let page_num = page.max(1);
        let page_str = page_num.to_string();
        let base_query = [("query", trimmed.to_string()), ("page", page_str)];

        match category {
            MediaCategory::All => {
                let val = self.get_json(api_key, "/search/multi", &base_query).await?;
                parse_paginated_list(&val, None, false)
            }
            MediaCategory::Movies => {
                let val = self.get_json(api_key, "/search/movie", &base_query).await?;
                parse_paginated_list(&val, Some("movie"), false)
            }
            MediaCategory::WebSeries => {
                let val = self.get_json(api_key, "/search/tv", &base_query).await?;
                let mut res = parse_paginated_list(&val, Some("tv"), false)?;
                res.items.retain(|item| !item.is_anime);
                Ok(res)
            }
            MediaCategory::Anime => {
                let val = self.get_json(api_key, "/search/multi", &base_query).await?;
                let mut res = parse_paginated_list(&val, None, true)?;
                if page_num == 1 && res.items.is_empty() {
                    let tv_val = self.get_json(api_key, "/search/tv", &base_query).await?;
                    res = parse_paginated_list(&tv_val, Some("tv"), true)?;
                }
                Ok(res)
            }
        }
    }

    pub async fn autocomplete(
        &self,
        api_key: &str,
        query: &str,
        category: MediaCategory,
    ) -> Result<Vec<MediaItem>, String> {
        let mut res = self.search(api_key, query, category, 1).await?;
        res.items.truncate(8);
        Ok(res.items)
    }

    pub async fn details(
        &self,
        api_key: &str,
        media_type: &str,
        tmdb_id: i64,
        region: &str,
    ) -> Result<MediaItem, String> {
        let normalized_type = if media_type == "tv" { "tv" } else { "movie" };
        let path = format!("/{normalized_type}/{tmdb_id}");
        let val = self
            .get_json(
                api_key,
                &path,
                &[(
                    "append_to_response",
                    "credits,videos,watch/providers,external_ids".to_string(),
                )],
            )
            .await?;

        parse_details_value(&val, normalized_type, region)
            .ok_or_else(|| "TMDB returned invalid details payload".to_string())
    }

    pub async fn find_by_imdb_id_for_type(
        &self,
        api_key: &str,
        imdb_id: &str,
        prefer_tv: bool,
    ) -> Result<Option<(String, i64, MediaItem)>, String> {
        let clean_id = imdb_id.trim();
        if clean_id.is_empty() {
            return Ok(None);
        }
        let path = format!("/find/{clean_id}");
        let val = self
            .get_json(
                api_key,
                &path,
                &[("external_source", "imdb_id".to_string())],
            )
            .await?;

        let order = if prefer_tv {
            [("tv_results", "tv"), ("movie_results", "movie")]
        } else {
            [("movie_results", "movie"), ("tv_results", "tv")]
        };

        for (arr_key, mtype) in order {
            if let Some(entry) = val
                .get(arr_key)
                .and_then(Value::as_array)
                .and_then(|arr| arr.first())
            {
                if let Some(mut item) = parse_summary_item(entry, Some(mtype)) {
                    item.imdb_id = clean_id.to_string();
                    return Ok(Some((mtype.to_string(), item.tmdb_id, item)));
                }
            }
        }

        Ok(None)
    }

    pub async fn get_external_ids(
        &self,
        api_key: &str,
        media_type: &str,
        tmdb_id: i64,
    ) -> Result<Option<String>, String> {
        let normalized_type = if media_type == "tv" { "tv" } else { "movie" };
        let path = format!("/{normalized_type}/{tmdb_id}/external_ids");
        let val = self.get_json(api_key, &path, &[]).await?;
        Ok(val
            .get("imdb_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| s.starts_with("tt"))
            .map(str::to_string))
    }

    pub async fn fetch_tv_season_episode_runtimes(
        &self,
        api_key: &str,
        tmdb_id: i64,
        season_count: i32,
    ) -> (Vec<i32>, Vec<Vec<i32>>) {
        if api_key.trim().is_empty() || tmdb_id <= 0 {
            return (Vec::new(), Vec::new());
        }
        let limit = if season_count > 0 {
            season_count.min(25)
        } else {
            10
        };
        let mut records = Vec::new();
        for s in 1..=limit {
            let path = format!("/tv/{tmdb_id}/season/{s}");
            match self.get_json(api_key, &path, &[]).await {
                Ok(val) => {
                    let eps = parse_tmdb_season_episodes_json(&val);
                    if eps.is_empty() && season_count <= 0 {
                        break;
                    }
                    for (ep_num, secs) in eps {
                        records.push((s, ep_num, secs));
                    }
                }
                Err(_) => {
                    if season_count <= 0 {
                        break;
                    }
                }
            }
        }
        crate::imdb::assemble_season_episode_data(&records)
    }

    pub async fn fetch_recommendations(
        &self,
        api_key: &str,
        media_type: &str,
        tmdb_id: i64,
    ) -> Result<Vec<MediaItem>, String> {
        if tmdb_id <= 0 {
            return Ok(Vec::new());
        }
        let normalized_type = if media_type == "tv" { "tv" } else { "movie" };
        let path = format!("/{normalized_type}/{tmdb_id}/recommendations");
        let val = self
            .get_json(api_key, &path, &[("page", "1".to_string())])
            .await?;
        let parsed = parse_paginated_list(&val, Some(normalized_type), false)?;
        Ok(parsed.items)
    }

    pub async fn fetch_clean_backdrop(
        &self,
        api_key: &str,
        media_type: &str,
        tmdb_id: i64,
    ) -> Result<Option<String>, String> {
        if api_key.trim().is_empty() || tmdb_id <= 0 {
            return Ok(None);
        }
        let normalized_type = if media_type == "tv" { "tv" } else { "movie" };
        let path = format!("/{normalized_type}/{tmdb_id}/images");
        let mut val = self
            .get_json(
                api_key,
                &path,
                &[("include_image_language", "en-US,null".to_string())],
            )
            .await?;
        let mut backdrops = parse_tmdb_image_list(&val);
        if backdrops.is_empty() {
            val = self
                .get_json(
                    api_key,
                    &path,
                    &[("include_image_language", "en,null".to_string())],
                )
                .await?;
            backdrops = parse_tmdb_image_list(&val);
        }
        Ok(select_best_tmdb_backdrop(&backdrops))
    }
}

#[derive(Debug, Clone, serde::Deserialize, PartialEq)]
pub struct TmdbImageInfo {
    #[serde(default)]
    pub file_path: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub aspect_ratio: f32,
    #[serde(default)]
    pub iso_639_1: Option<String>,
    #[serde(default)]
    pub vote_average: f32,
    #[serde(default)]
    pub vote_count: u32,
}

pub fn parse_tmdb_image_list(val: &Value) -> Vec<TmdbImageInfo> {
    val.get("backdrops")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|entry| serde_json::from_value::<TmdbImageInfo>(entry.clone()).ok())
                .collect()
        })
        .unwrap_or_default()
}

pub fn select_best_tmdb_backdrop(backdrops: &[TmdbImageInfo]) -> Option<String> {
    let target_ar = 16.0_f32 / 9.0_f32;
    let best = backdrops
        .iter()
        .filter_map(|b| {
            let path = b.file_path.trim();
            if path.is_empty() || b.width < 600 {
                return None;
            }
            let ar = if b.aspect_ratio > 0.0 {
                b.aspect_ratio
            } else if b.height > 0 {
                b.width as f32 / b.height as f32
            } else {
                0.0
            };
            if ar < 1.35 {
                return None;
            }
            let lang_tier: u8 = match b.iso_639_1.as_deref().map(str::trim) {
                None | Some("") => 3,
                Some(lang)
                    if lang.eq_ignore_ascii_case("en") || lang.eq_ignore_ascii_case("en-US") =>
                {
                    2
                }
                Some(_) => 1,
            };
            let in_ideal_ar = (1.45..=2.15).contains(&ar);
            let is_hd = b.width >= 1280;
            let area = (b.width as u64).saturating_mul(b.height as u64);
            let ar_dist = (ar - target_ar).abs();
            Some((b, lang_tier, in_ideal_ar, is_hd, area, ar_dist))
        })
        .max_by(|a, b| {
            a.1.cmp(&b.1)
                .then_with(|| a.2.cmp(&b.2))
                .then_with(|| a.3.cmp(&b.3))
                .then_with(|| a.0.vote_count.cmp(&b.0.vote_count))
                .then_with(|| a.0.vote_average.total_cmp(&b.0.vote_average))
                .then_with(|| a.4.cmp(&b.4))
                .then_with(|| b.5.total_cmp(&a.5))
        })?;

    let clean_path = best.0.file_path.trim();
    let prefixed = if clean_path.starts_with('/') {
        clean_path.to_string()
    } else {
        format!("/{clean_path}")
    };
    Some(format!("https://image.tmdb.org/t/p/w1280{prefixed}"))
}

pub fn parse_tmdb_season_episodes_json(val: &Value) -> Vec<(i32, i32)> {
    let Some(arr) = val.get("episodes").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(arr.len());
    for ep in arr {
        let ep_num = ep
            .get("episode_number")
            .and_then(Value::as_i64)
            .unwrap_or(0) as i32;
        if ep_num < 1 {
            continue;
        }
        let mins = ep.get("runtime").and_then(Value::as_i64).unwrap_or(0).max(0) as i32;
        out.push((ep_num, mins.saturating_mul(60)));
    }
    out
}

pub fn parse_paginated_list(
    val: &Value,
    default_media_type: Option<&str>,
    only_anime: bool,
) -> Result<PaginatedResults, String> {
    let page = val.get("page").and_then(Value::as_u64).unwrap_or(1).max(1) as u32;
    let total_pages = val
        .get("total_pages")
        .and_then(Value::as_u64)
        .unwrap_or(1)
        .max(1) as u32;

    let results = val
        .get("results")
        .and_then(Value::as_array)
        .ok_or_else(|| "TMDB response missing 'results' array".to_string())?;

    let mut items = Vec::with_capacity(results.len());
    for entry in results {
        if let Some(item) = parse_summary_item(entry, default_media_type) {
            if only_anime && !item.is_anime {
                continue;
            }
            items.push(item);
        }
    }

    Ok(PaginatedResults {
        items,
        page,
        total_pages,
    })
}

pub fn parse_summary_item(val: &Value, default_media_type: Option<&str>) -> Option<MediaItem> {
    let media_type = val
        .get("media_type")
        .and_then(Value::as_str)
        .or(default_media_type)
        .unwrap_or("movie");

    if media_type != "movie" && media_type != "tv" {
        return None;
    }

    let tmdb_id = val.get("id").and_then(Value::as_i64)?;
    if tmdb_id <= 0 {
        return None;
    }

    let title = extract_title(val, media_type);
    if title.is_empty() {
        return None;
    }

    let original_title = extract_original_title(val, media_type);
    let release_year = extract_release_year(val, media_type);

    let genre_ids = extract_genre_ids(val);
    let origin_countries = extract_string_array(val.get("origin_country"));
    let production_countries = extract_production_countries(val);
    let original_language = val
        .get("original_language")
        .and_then(Value::as_str)
        .unwrap_or("");

    let is_anime = detect_is_anime(
        &genre_ids,
        &origin_countries,
        &production_countries,
        original_language,
    );

    let genres: Vec<String> = genre_ids
        .iter()
        .filter_map(|&id| tmdb_genre_id_to_name(id))
        .map(str::to_string)
        .collect();

    Some(MediaItem {
        imdb_id: String::new(),
        tmdb_id,
        media_type: media_type.to_string(),
        is_anime,
        title,
        original_title,
        tagline: String::new(),
        overview: str_field(val, "overview"),
        release_year,
        poster_path: str_field(val, "poster_path"),
        backdrop_path: str_field(val, "backdrop_path"),
        imdb_rating: 0.0,
        tmdb_rating: val
            .get("vote_average")
            .and_then(Value::as_f64)
            .unwrap_or(0.0),
        data_source: "TMDB Fallback".to_string(),
        genres,
        runtime: 0,
        total_seasons: 0,
        total_episodes: 0,
        season_episode_counts: Vec::new(),
        season_episode_runtimes: Vec::new(),
        cast: Vec::new(),
        trailer_url: None,
        watch_providers: None,
        rotten_tomatoes: None,
        metacritic_score: None,
    })
}

fn tmdb_genre_id_to_name(id: i64) -> Option<&'static str> {
    match id {
        28 => Some("Action"),
        12 => Some("Adventure"),
        16 => Some("Animation"),
        35 => Some("Comedy"),
        80 => Some("Crime"),
        99 => Some("Documentary"),
        18 => Some("Drama"),
        10751 => Some("Family"),
        14 => Some("Fantasy"),
        36 => Some("History"),
        27 => Some("Horror"),
        10402 => Some("Music"),
        9648 => Some("Mystery"),
        10749 => Some("Romance"),
        878 => Some("Science Fiction"),
        10770 => Some("TV Movie"),
        53 => Some("Thriller"),
        10752 => Some("War"),
        37 => Some("Western"),
        10759 => Some("Action & Adventure"),
        10762 => Some("Kids"),
        10763 => Some("News"),
        10764 => Some("Reality"),
        10765 => Some("Sci-Fi & Fantasy"),
        10766 => Some("Soap"),
        10767 => Some("Talk"),
        10768 => Some("War & Politics"),
        _ => None,
    }
}

pub fn parse_details_value(val: &Value, media_type: &str, region: &str) -> Option<MediaItem> {
    let tmdb_id = val.get("id").and_then(Value::as_i64)?;
    if tmdb_id <= 0 {
        return None;
    }

    let title = extract_title(val, media_type);
    let original_title = extract_original_title(val, media_type);
    let release_year = extract_release_year(val, media_type);

    let mut genres = Vec::new();
    let mut genre_ids = extract_genre_ids(val);
    if let Some(arr) = val.get("genres").and_then(Value::as_array) {
        for g in arr {
            if let Some(id) = g.get("id").and_then(Value::as_i64) {
                if !genre_ids.contains(&id) {
                    genre_ids.push(id);
                }
            }
            if let Some(name) = g.get("name").and_then(Value::as_str) {
                let name = name.trim();
                if !name.is_empty() {
                    genres.push(name.to_string());
                }
            }
        }
    }

    let origin_countries = extract_string_array(val.get("origin_country"));
    let production_countries = extract_production_countries(val);
    let original_language = val
        .get("original_language")
        .and_then(Value::as_str)
        .unwrap_or("");
    let is_anime = detect_is_anime(
        &genre_ids,
        &origin_countries,
        &production_countries,
        original_language,
    );

    let runtime = if media_type == "movie" {
        val.get("runtime").and_then(Value::as_i64).unwrap_or(0) as i32
    } else {
        val.get("episode_run_time")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(Value::as_i64)
            .or_else(|| {
                val.get("last_episode_to_air")
                    .and_then(|e| e.get("runtime"))
                    .and_then(Value::as_i64)
            })
            .unwrap_or(0) as i32
    };

    let mut season_entries: Vec<(i32, i32)> = val
        .get("seasons")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|s| {
                    let num = s.get("season_number").and_then(Value::as_i64).unwrap_or(0) as i32;
                    let count = s.get("episode_count").and_then(Value::as_i64).unwrap_or(0) as i32;
                    (num >= 1 && count > 0).then_some((num, count))
                })
                .collect()
        })
        .unwrap_or_default();
    season_entries.sort_by_key(|(num, _)| *num);
    let season_episode_counts: Vec<i32> = season_entries.into_iter().map(|(_, c)| c).collect();

    let total_seasons = if !season_episode_counts.is_empty() {
        season_episode_counts.len() as i32
    } else {
        val.get("number_of_seasons")
            .and_then(Value::as_i64)
            .unwrap_or(0) as i32
    };
    let total_episodes = val
        .get("number_of_episodes")
        .and_then(Value::as_i64)
        .unwrap_or(0) as i32;

    let cast = parse_cast(val);
    let trailer_url = parse_trailer_url(val);
    let watch_providers = Some(parse_watch_providers(val, media_type, tmdb_id, region));
    let imdb_id = val
        .get("external_ids")
        .and_then(|e| e.get("imdb_id"))
        .and_then(Value::as_str)
        .or_else(|| val.get("imdb_id").and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| s.starts_with("tt"))
        .unwrap_or("")
        .to_string();

    Some(MediaItem {
        imdb_id,
        tmdb_id,
        media_type: media_type.to_string(),
        is_anime,
        title,
        original_title,
        tagline: str_field(val, "tagline"),
        overview: str_field(val, "overview"),
        release_year,
        poster_path: str_field(val, "poster_path"),
        backdrop_path: str_field(val, "backdrop_path"),
        imdb_rating: 0.0,
        tmdb_rating: val
            .get("vote_average")
            .and_then(Value::as_f64)
            .unwrap_or(0.0),
        data_source: "TMDB Fallback".to_string(),
        genres,
        runtime,
        total_seasons,
        total_episodes,
        season_episode_counts,
        season_episode_runtimes: Vec::new(),
        cast,
        trailer_url,
        watch_providers,
        rotten_tomatoes: None,
        metacritic_score: None,
    })
}

fn parse_cast(val: &Value) -> Vec<CastMember> {
    let Some(arr) = val
        .get("credits")
        .and_then(|c| c.get("cast"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };

    arr.iter()
        .filter_map(|c| {
            let id = c.get("id").and_then(Value::as_i64).unwrap_or(0);
            let name = str_field(c, "name");
            if name.is_empty() {
                return None;
            }
            Some(CastMember {
                id,
                name,
                character: str_field(c, "character"),
                profile_path: str_field(c, "profile_path"),
            })
        })
        .take(12)
        .collect()
}

fn parse_trailer_url(val: &Value) -> Option<String> {
    let videos = val
        .get("videos")
        .and_then(|v| v.get("results"))
        .and_then(Value::as_array)?;

    let mut best_score = -1i32;
    let mut best_key: Option<String> = None;

    for v in videos {
        let site = v.get("site").and_then(Value::as_str).unwrap_or("");
        if !site.eq_ignore_ascii_case("YouTube") {
            continue;
        }
        let key = v.get("key").and_then(Value::as_str).unwrap_or("").trim();
        if key.is_empty() {
            continue;
        }

        let vtype = v.get("type").and_then(Value::as_str).unwrap_or("");
        let official = v.get("official").and_then(Value::as_bool).unwrap_or(false);

        let score = match (vtype, official) {
            ("Trailer", true) => 4,
            ("Trailer", false) => 3,
            ("Teaser", true) => 2,
            ("Teaser", false) => 1,
            _ => 0,
        };

        if score > best_score {
            best_score = score;
            best_key = Some(key.to_string());
        }
    }

    best_key.map(|k| format!("https://www.youtube.com/watch?v={k}"))
}

fn parse_watch_providers(
    val: &Value,
    media_type: &str,
    tmdb_id: i64,
    region: &str,
) -> WatchProvidersResult {
    let region_upper = region.trim().to_ascii_uppercase();
    let fallback_link =
        format!("https://www.themoviedb.org/{media_type}/{tmdb_id}/watch?locale={region_upper}");

    let region_obj = val
        .get("watch/providers")
        .and_then(|wp| wp.get("results"))
        .and_then(|r| r.get(&region_upper));

    let Some(obj) = region_obj else {
        return WatchProvidersResult {
            region: region_upper,
            link: fallback_link,
            ..Default::default()
        };
    };

    let link = obj
        .get("link")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or(fallback_link);

    let mut streaming: Vec<WatchProvider> = Vec::new();
    for key in ["flatrate", "free", "ads"] {
        streaming.extend(parse_provider_list(obj.get(key)));
    }
    streaming.sort_by_key(|p| p.display_priority);

    let mut seen_ids = std::collections::HashSet::new();
    let mut seen_names = std::collections::HashSet::new();
    streaming.retain(|p| {
        let norm_name = p.provider_name.trim().to_ascii_lowercase();
        seen_ids.insert(p.provider_id) && seen_names.insert(norm_name)
    });

    WatchProvidersResult {
        region: region_upper,
        link,
        flatrate: streaming,
        rent: Vec::new(),
        buy: Vec::new(),
    }
}

fn parse_provider_list(val: Option<&Value>) -> Vec<WatchProvider> {
    let Some(arr) = val.and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut providers: Vec<WatchProvider> = arr
        .iter()
        .filter_map(|p| {
            let provider_id = p.get("provider_id").and_then(Value::as_i64)?;
            let provider_name = str_field(p, "provider_name");
            if provider_name.is_empty() {
                return None;
            }
            Some(WatchProvider {
                provider_id,
                provider_name,
                logo_path: str_field(p, "logo_path"),
                display_priority: p
                    .get("display_priority")
                    .and_then(Value::as_i64)
                    .unwrap_or(999) as i32,
            })
        })
        .collect();

    providers.sort_by_key(|p| p.display_priority);
    providers
}

fn str_field(val: &Value, key: &str) -> String {
    val.get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string()
}

fn extract_title(val: &Value, media_type: &str) -> String {
    if media_type == "tv" {
        let name = str_field(val, "name");
        if !name.is_empty() {
            return name;
        }
    }
    let title = str_field(val, "title");
    if !title.is_empty() {
        return title;
    }
    str_field(val, "name")
}

fn extract_original_title(val: &Value, media_type: &str) -> String {
    if media_type == "tv" {
        let name = str_field(val, "original_name");
        if !name.is_empty() {
            return name;
        }
    }
    let title = str_field(val, "original_title");
    if !title.is_empty() {
        return title;
    }
    str_field(val, "original_name")
}

fn extract_release_year(val: &Value, media_type: &str) -> String {
    let date_key = if media_type == "tv" {
        "first_air_date"
    } else {
        "release_date"
    };
    let raw = val
        .get(date_key)
        .and_then(Value::as_str)
        .or_else(|| val.get("release_date").and_then(Value::as_str))
        .or_else(|| val.get("first_air_date").and_then(Value::as_str))
        .unwrap_or("");
    raw.chars().take(4).collect()
}

fn extract_genre_ids(val: &Value) -> Vec<i64> {
    val.get("genre_ids")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default()
}

fn extract_string_array(val: Option<&Value>) -> Vec<String> {
    val.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn extract_production_countries(val: &Value) -> Vec<String> {
    val.get("production_countries")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|c| c.get("iso_3166_1").and_then(Value::as_str))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn v3_vs_v4_auth_detection() {
        let v3_key = "a1b2c3d4e5f60718293a4b5c6d7e8f90";
        assert_eq!(classify_auth(v3_key), AuthMode::ApiKey(v3_key));

        let v4_jwt = "eyJhbGciOiJIUzI1NiJ9.eyJhdWQiOiIxMjM0NTY3ODkwYWJjZGVmIiwic3ViIjoiMTIzIn0.signature_part_long_enough";
        assert_eq!(classify_auth(v4_jwt), AuthMode::Bearer(v4_jwt));
    }

    #[test]
    fn anime_detection_rules() {
        // Animation (16) + JP origin_country -> anime
        assert!(detect_is_anime(&[16, 18], &["JP".into()], &[], "en"));
        // Animation (16) + JP production_country -> anime
        assert!(detect_is_anime(&[16], &[], &["JP".into()], "en"));
        // Animation (16) + ja original_language -> anime
        assert!(detect_is_anime(&[16], &["US".into()], &[], "ja"));
        // Non-JP animation (e.g., Pixar / Arcane) -> NOT anime
        assert!(!detect_is_anime(&[16, 12], &["US".into()], &["US".into()], "en"));
        // Live-action Japanese drama without genre 16 -> NOT anime
        assert!(!detect_is_anime(&[18], &["JP".into()], &["JP".into()], "ja"));
    }

    #[test]
    fn search_multi_drops_person_and_filters_anime() {
        let payload = json!({
            "page": 1,
            "total_pages": 2,
            "results": [
                {
                    "id": 1,
                    "media_type": "person",
                    "name": "Hayao Miyazaki"
                },
                {
                    "id": 129,
                    "media_type": "movie",
                    "title": "Spirited Away",
                    "original_title": "千と千尋の神隠し",
                    "release_date": "2001-07-20",
                    "genre_ids": [16, 14],
                    "original_language": "ja",
                    "vote_average": 8.5
                },
                {
                    "id": 157336,
                    "media_type": "movie",
                    "title": "Interstellar",
                    "release_date": "2014-11-05",
                    "genre_ids": [12, 18, 878],
                    "original_language": "en",
                    "vote_average": 8.4
                }
            ]
        });

        let all = parse_paginated_list(&payload, None, false).unwrap();
        assert_eq!(all.items.len(), 2);
        assert!(all.items.iter().all(|i| i.media_type != "person"));
        assert!(all.items[0].is_anime);
        assert!(!all.items[1].is_anime);

        let anime_only = parse_paginated_list(&payload, None, true).unwrap();
        assert_eq!(anime_only.items.len(), 1);
        assert_eq!(anime_only.items[0].title, "Spirited Away");
    }

    #[test]
    fn parse_watch_providers_filters_strictly_to_streaming_and_deduplicates() {
        let payload = json!({
            "watch/providers": {
                "results": {
                    "IN": {
                        "link": "https://www.themoviedb.org/movie/100/watch?locale=IN",
                        "flatrate": [
                            { "provider_id": 8, "provider_name": "Netflix", "logo_path": "/n.png", "display_priority": 1 },
                            { "provider_id": 119, "provider_name": "Amazon Prime Video", "logo_path": "/p.png", "display_priority": 2 }
                        ],
                        "free": [
                            { "provider_id": 8, "provider_name": "Netflix", "logo_path": "/n.png", "display_priority": 5 },
                            { "provider_id": 192, "provider_name": "YouTube Free", "logo_path": "/y.png", "display_priority": 10 }
                        ],
                        "ads": [
                            { "provider_id": 531, "provider_name": "JioCinema", "logo_path": "/j.png", "display_priority": 4 }
                        ],
                        "rent": [
                            { "provider_id": 2, "provider_name": "Apple TV", "logo_path": "/a.png", "display_priority": 3 }
                        ],
                        "buy": [
                            { "provider_id": 3, "provider_name": "Google Play Movies", "logo_path": "/g.png", "display_priority": 6 }
                        ]
                    }
                }
            }
        });

        let wp = parse_watch_providers(&payload, "movie", 100, "in");
        let names: Vec<&str> = wp.flatrate.iter().map(|p| p.provider_name.as_str()).collect();
        assert_eq!(names, vec!["Netflix", "Amazon Prime Video", "JioCinema", "YouTube Free"]);
        assert!(wp.rent.is_empty());
        assert!(wp.buy.is_empty());
    }

    #[test]
    fn parse_details_value_extracts_sorted_season_episode_counts() {
        let payload = json!({
            "id": 1396,
            "name": "Breaking Bad",
            "first_air_date": "2008-01-20",
            "number_of_seasons": 5,
            "number_of_episodes": 62,
            "seasons": [
                { "season_number": 0, "episode_count": 11 },
                { "season_number": 2, "episode_count": 13 },
                { "season_number": 1, "episode_count": 7 },
                { "season_number": 5, "episode_count": 16 },
                { "season_number": 3, "episode_count": 13 },
                { "season_number": 4, "episode_count": 13 }
            ]
        });

        let item = parse_details_value(&payload, "tv", "US").expect("valid tv details");
        assert_eq!(item.season_episode_counts, vec![7, 13, 13, 13, 16]);
        assert_eq!(item.total_seasons, 5);
        assert_eq!(item.total_episodes, 62);

        let season_json = json!({
            "episodes": [
                { "episode_number": 1, "runtime": 47 },
                { "episode_number": 2, "runtime": 78 }
            ]
        });
        assert_eq!(
            parse_tmdb_season_episodes_json(&season_json),
            vec![(1, 2820), (2, 4680)]
        );
    }

    #[test]
    fn recommendations_payload_filters_out_person_entries() {
        let payload = json!({
            "page": 1,
            "total_pages": 1,
            "results": [
                {
                    "id": 99,
                    "media_type": "person",
                    "name": "Denis Villeneuve"
                },
                {
                    "id": 329865,
                    "media_type": "movie",
                    "title": "Arrival",
                    "release_date": "2016-11-10",
                    "genre_ids": [18, 878, 9648],
                    "original_language": "en",
                    "vote_average": 7.6
                }
            ]
        });

        let parsed = parse_paginated_list(&payload, Some("movie"), false).unwrap();
        assert_eq!(parsed.items.len(), 1);
        assert_eq!(parsed.items[0].title, "Arrival");
        assert_eq!(parsed.items[0].media_type, "movie");
    }

    #[test]
    fn select_best_tmdb_backdrop_prefers_textless_16_9_and_rejects_vertical() {
        let candidates = vec![
            TmdbImageInfo {
                file_path: "/vertical_poster.jpg".to_string(),
                width: 1000,
                height: 1500,
                aspect_ratio: 0.67,
                iso_639_1: None,
                vote_average: 9.0,
                vote_count: 500,
            },
            TmdbImageInfo {
                file_path: "/english_text.jpg".to_string(),
                width: 1920,
                height: 1080,
                aspect_ratio: 1.778,
                iso_639_1: Some("en".to_string()),
                vote_average: 8.5,
                vote_count: 100,
            },
            TmdbImageInfo {
                file_path: "/foreign_text.jpg".to_string(),
                width: 3840,
                height: 2160,
                aspect_ratio: 1.778,
                iso_639_1: Some("fr".to_string()),
                vote_average: 9.5,
                vote_count: 200,
            },
            TmdbImageInfo {
                file_path: "/textless_lower_votes.jpg".to_string(),
                width: 1920,
                height: 1080,
                aspect_ratio: 1.778,
                iso_639_1: None,
                vote_average: 7.0,
                vote_count: 10,
            },
            TmdbImageInfo {
                file_path: "/textless_best.jpg".to_string(),
                width: 1920,
                height: 1080,
                aspect_ratio: 1.778,
                iso_639_1: None,
                vote_average: 7.8,
                vote_count: 42,
            },
        ];
        assert_eq!(
            select_best_tmdb_backdrop(&candidates).as_deref(),
            Some("https://image.tmdb.org/t/p/w1280/textless_best.jpg")
        );

        let only_vertical = vec![candidates[0].clone()];
        assert_eq!(select_best_tmdb_backdrop(&only_vertical), None);

        // Tie-breaker by vote_average then pixel area
        let tie_candidates = vec![
            TmdbImageInfo {
                file_path: "/hd_1280.jpg".to_string(),
                width: 1280,
                height: 720,
                aspect_ratio: 1.778,
                iso_639_1: Some("".to_string()),
                vote_average: 8.0,
                vote_count: 20,
            },
            TmdbImageInfo {
                file_path: "/fhd_1920.jpg".to_string(),
                width: 1920,
                height: 1080,
                aspect_ratio: 1.778,
                iso_639_1: None,
                vote_average: 8.0,
                vote_count: 20,
            },
        ];
        assert_eq!(
            select_best_tmdb_backdrop(&tie_candidates).as_deref(),
            Some("https://image.tmdb.org/t/p/w1280/fhd_1920.jpg")
        );
    }
}
