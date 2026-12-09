use crate::db::{
    load_discover_cache_at_path, load_library_item_at_path, lookup_imdb_ratings_at_path,
    save_discover_cache_at_path,
};
use crate::imdb::{
    fetch_jikan_anime_details, fetch_tvmaze_details, fetch_wikipedia_synopsis, round_one_decimal,
    ImdbClient,
};
use crate::models::{AppEvent, MediaCategory, MediaItem, PaginatedResults};
use crate::tmdb::{install_rustls_provider, TmdbClient};
use crate::trailer_player::{
    fetch_keyless_youtube_trailer, playable_trailer_video_id, supports_inline_trailer,
};
use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

const RETRY_BACKOFF_MS: [u64; 2] = [700, 1800];

/// Shared `reqwest::ClientBuilder` tuned for slow or high-latency connections.
pub fn resilient_client_builder() -> reqwest::ClientBuilder {
    install_rustls_provider();
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(35))
        .tcp_keepalive(Duration::from_secs(30))
}

/// Format `reqwest::Error` cleanly without exposing raw URLs or transport internals.
pub fn format_reqwest_error(err: &reqwest::Error) -> String {
    if err.is_timeout() {
        "Connection timed out while fetching titles. Your network speed appears slower than usual—click Retry to try again.".to_string()
    } else if err.is_connect() {
        "Unable to reach the metadata server. Check your internet connection and click Retry."
            .to_string()
    } else {
        "Network request failed due to an unstable connection. Click Retry to try again."
            .to_string()
    }
}

/// Execute a GET/POST `reqwest::RequestBuilder` with up to 2 automatic retries (`700ms`, `1800ms`)
/// on timeouts, connection errors, or transient `502`/`503`/`504` gateway responses.
pub async fn send_with_retry<F>(mut build_request: F) -> Result<reqwest::Response, String>
where
    F: FnMut() -> reqwest::RequestBuilder,
{
    let total_attempts = 1 + RETRY_BACKOFF_MS.len();
    for attempt in 0..total_attempts {
        match build_request().send().await {
            Ok(resp) => {
                let code = resp.status().as_u16();
                if matches!(code, 502 | 503 | 504) && attempt < RETRY_BACKOFF_MS.len() {
                    tokio::time::sleep(Duration::from_millis(RETRY_BACKOFF_MS[attempt])).await;
                    continue;
                }
                return Ok(resp);
            }
            Err(err) => {
                if (err.is_timeout() || err.is_connect()) && attempt < RETRY_BACKOFF_MS.len() {
                    tokio::time::sleep(Duration::from_millis(RETRY_BACKOFF_MS[attempt])).await;
                    continue;
                }
                return Err(format_reqwest_error(&err));
            }
        }
    }
    unreachable!("retry loop always returns on final attempt")
}

#[derive(Clone)]
pub struct MediaService {
    imdb: ImdbClient,
    tmdb: TmdbClient,
}

impl MediaService {
    pub fn new() -> Result<Self, String> {
        let imdb = ImdbClient::new()?;
        let tmdb = TmdbClient::new()?;
        Ok(Self { imdb, tmdb })
    }

    pub async fn sync_imdb_ratings(&self, db_path: &Path) -> Result<usize, String> {
        self.imdb.download_and_sync_ratings(db_path).await
    }

    /// Native Discover via IMDb Suggestion JSON + `imdb_ratings` dataset; falls back to TMDB only if IMDb fails/empty AND TMDB key is set.
    /// Persists successful feeds into SQLite `discover_cache` and falls back to cached titles on slow/offline errors.
    pub async fn discover(
        &self,
        category: MediaCategory,
        page: u32,
        tmdb_api_key: &str,
        db_path: &Path,
    ) -> Result<PaginatedResults, String> {
        let live_result = match self.imdb.fetch_discover(category, page, db_path).await {
            Ok(mut res) if !res.items.is_empty() => {
                hydrate_items_from_ratings_db(&mut res.items, db_path);
                Ok(res)
            }
            Ok(empty_res) => {
                if !tmdb_api_key.trim().is_empty() {
                    match self.tmdb.discover(tmdb_api_key, category, page).await {
                        Ok(mut tmdb_res) => {
                            hydrate_items_from_ratings_db(&mut tmdb_res.items, db_path);
                            Ok(tmdb_res)
                        }
                        Err(err) => Err(err),
                    }
                } else {
                    Ok(empty_res)
                }
            }
            Err(err) => {
                if !tmdb_api_key.trim().is_empty() {
                    match self.tmdb.discover(tmdb_api_key, category, page).await {
                        Ok(mut tmdb_res) => {
                            hydrate_items_from_ratings_db(&mut tmdb_res.items, db_path);
                            Ok(tmdb_res)
                        }
                        Err(tmdb_err) => Err(tmdb_err),
                    }
                } else {
                    Err(err)
                }
            }
        };

        finalize_discover_with_cache(live_result, category, page, db_path).await
    }

    /// Search IMDb Suggestion JSON + `imdb_ratings` first (with optional OMDb), falling back to TMDB only if IMDb fails or returns zero results.
    pub async fn search(
        &self,
        query: &str,
        category: MediaCategory,
        page: u32,
        omdb_api_key: &str,
        tmdb_api_key: &str,
        db_path: &Path,
    ) -> Result<PaginatedResults, String> {
        let imdb_res = self.imdb.search(query, category, page, omdb_api_key).await;

        match imdb_res {
            Ok(mut res) if !res.items.is_empty() => {
                hydrate_items_from_ratings_db(&mut res.items, db_path);
                Ok(res)
            }
            Ok(empty_res) => {
                if !tmdb_api_key.trim().is_empty() {
                    match self.tmdb.search(tmdb_api_key, query, category, page).await {
                        Ok(mut tmdb_res) if !tmdb_res.items.is_empty() => {
                            hydrate_items_from_ratings_db(&mut tmdb_res.items, db_path);
                            Ok(tmdb_res)
                        }
                        _ => Ok(empty_res),
                    }
                } else {
                    Ok(empty_res)
                }
            }
            Err(err) => {
                if !tmdb_api_key.trim().is_empty() {
                    let mut tmdb_res = self
                        .tmdb
                        .search(tmdb_api_key, query, category, page)
                        .await?;
                    hydrate_items_from_ratings_db(&mut tmdb_res.items, db_path);
                    Ok(tmdb_res)
                } else {
                    Err(err)
                }
            }
        }
    }

    /// Live autocomplete via IMDb Suggestion JSON + `imdb_ratings` first, falling back to TMDB only if needed.
    pub async fn autocomplete(
        &self,
        query: &str,
        category: MediaCategory,
        tmdb_api_key: &str,
        db_path: &Path,
    ) -> Result<Vec<MediaItem>, String> {
        match self.imdb.autocomplete(query, category).await {
            Ok(mut items) if !items.is_empty() => {
                hydrate_items_from_ratings_db(&mut items, db_path);
                Ok(items)
            }
            Ok(empty) => {
                if !tmdb_api_key.trim().is_empty() {
                    self.tmdb
                        .autocomplete(tmdb_api_key, query, category)
                        .await
                        .or(Ok(empty))
                } else {
                    Ok(empty)
                }
            }
            Err(err) => {
                if !tmdb_api_key.trim().is_empty() {
                    self.tmdb.autocomplete(tmdb_api_key, query, category).await
                } else {
                    Err(err)
                }
            }
        }
    }

    /// Always resolve `imdb_id` first, preserve saved library fields, apply `imdb_ratings` dataset
    /// + OMDb (if set) + keyless Jikan/TVMaze/Wikidata+Wikipedia metadata, optionally enrich via
    /// TMDB when configured, and fetch keyless YouTube trailers for Movies.
    pub async fn load_details_progressive(
        &self,
        base_item: MediaItem,
        tmdb_api_key: &str,
        omdb_api_key: &str,
        region: &str,
        db_path: &Path,
        req_id: u64,
        tx: &mpsc::Sender<AppEvent>,
        ctx: &egui::Context,
    ) {
        let tmdb_key = tmdb_api_key.trim();
        let has_tmdb = !tmdb_key.is_empty();
        let mut current = base_item.clone();

        // 0. Resolve imdb_id if missing (TMDB /external_ids first if tmdb_id > 0, then IMDb suggestion)
        if current.imdb_id.trim().is_empty() {
            if has_tmdb && current.tmdb_id > 0 {
                if let Ok(Some(ext_imdb)) = self
                    .tmdb
                    .get_external_ids(tmdb_key, &current.media_type, current.tmdb_id)
                    .await
                {
                    current.imdb_id = ext_imdb;
                }
            }
            if current.imdb_id.trim().is_empty() {
                if let Some(resolved) = self
                    .imdb
                    .resolve_imdb_id_by_title(
                        &current.title,
                        &current.release_year,
                        current.media_type == "tv",
                    )
                    .await
                {
                    current.imdb_id = resolved;
                }
            }
        }

        // 1. Check local SQLite library and preserve any saved overview, genres, runtime, seasons/episodes
        if let Some(saved) =
            load_library_item_at_path(db_path, &current.imdb_id, current.tmdb_id, &current.media_type)
        {
            fill_missing_imdb_details(&mut current, &saved);
        }

        // 2. Official IMDb dataset rating (imdb_ratings) + OMDb API (if OMDB_API_KEY is configured)
        hydrate_items_from_ratings_db(std::slice::from_mut(&mut current), db_path);

        let mut enriched_early = false;
        if !current.imdb_id.trim().is_empty() {
            if let Ok(imdb_full) = self
                .imdb
                .fetch_imdb_details(&current.imdb_id, omdb_api_key, db_path)
                .await
            {
                merge_imdb_details(&mut current, &imdb_full);
                enriched_early = true;
            }
        }

        // 3. Keyless Jikan (Anime) or TVMaze (Web Series) lookup for overview, genres, runtime, episodes, cast
        if current.is_anime
            && (current.overview.trim().is_empty()
                || current.genres.is_empty()
                || current.runtime <= 0
                || current.total_episodes <= 0)
        {
            if let Some(jikan_item) = fetch_jikan_anime_details(
                self.imdb.http_client(),
                &current.title,
                &current.release_year,
            )
            .await
            {
                fill_missing_imdb_details(&mut current, &jikan_item);
                enriched_early = true;
            }
        } else if !current.is_anime
            && current.media_type == "tv"
            && (current.overview.trim().is_empty()
                || current.genres.is_empty()
                || current.runtime <= 0
                || current.cast.is_empty())
        {
            if let Some(tvmaze_item) =
                fetch_tvmaze_details(self.imdb.http_client(), &current.imdb_id, &current.title)
                    .await
            {
                fill_missing_imdb_details(&mut current, &tvmaze_item);
                enriched_early = true;
            }
        }

        // 4. Universal keyless Wikidata (P345) + Wikipedia Summary API fallback for Movies, Web Series, and Anime
        if current.overview.trim().is_empty() {
            if let Some(wiki_synopsis) = fetch_wikipedia_synopsis(
                self.imdb.http_client(),
                &current.imdb_id,
                &current.title,
                &current.release_year,
                current.media_type == "tv",
                current.is_anime,
            )
            .await
            {
                let trimmed = wiki_synopsis.trim();
                if !trimmed.is_empty() {
                    current.overview = trimmed.to_string();
                    enriched_early = true;
                }
            }
        }

        if enriched_early {
            let _ = tx.send(AppEvent::DetailsLoaded {
                req_id,
                is_final: false,
                result: Ok(current.clone()),
            });
            ctx.request_repaint();
        }

        // 5. Optional secondary TMDB enrichment (extra backdrops, providers, cast portraits)
        if has_tmdb {
            let prefer_tv = current.media_type == "tv";
            let tmdb_target = if current.tmdb_id > 0 {
                Ok(Some((current.media_type.clone(), current.tmdb_id)))
            } else if !current.imdb_id.trim().is_empty() {
                self.tmdb
                    .find_by_imdb_id_for_type(tmdb_key, &current.imdb_id, prefer_tv)
                    .await
                    .map(|opt| opt.map(|(mtype, tid, _)| (mtype, tid)))
            } else {
                Ok(None)
            };

            if let Ok(Some((tmdb_type, tmdb_id))) = tmdb_target {
                if let Ok(tmdb_full) = self.tmdb.details(tmdb_key, &tmdb_type, tmdb_id, region).await
                {
                    merge_tmdb_secondary_assets(&mut current, &tmdb_full);
                }
            }
        }

        // 5b. Keyless YouTube trailer lookup for Movies (runs even with zero API keys configured)
        if supports_inline_trailer(&current) && playable_trailer_video_id(&current).is_none() {
            if let Some(yt_url) = fetch_keyless_youtube_trailer(
                self.imdb.http_client(),
                &current.title,
                &current.release_year,
            )
            .await
            {
                current.trailer_url = Some(yt_url);
            }
        }

        // 6. Emit final enriched item (with synopsis, genres, runtime, and Movie trailer if available)
        let _ = tx.send(AppEvent::DetailsLoaded {
            req_id,
            is_final: true,
            result: Ok(current),
        });
        ctx.request_repaint();
    }
}

async fn load_discover_cache_async(
    db_path: &Path,
    category: MediaCategory,
    page: u32,
) -> Option<Vec<MediaItem>> {
    let db_path_owned = db_path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        load_discover_cache_at_path(&db_path_owned, category, page)
            .ok()
            .flatten()
    })
    .await
    .ok()
    .flatten()
}

pub(crate) async fn finalize_discover_with_cache(
    live_result: Result<PaginatedResults, String>,
    category: MediaCategory,
    page: u32,
    db_path: &Path,
) -> Result<PaginatedResults, String> {
    match live_result {
        Ok(res) if !res.items.is_empty() => {
            let db_path_owned = db_path.to_path_buf();
            let items_to_cache = res.items.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let _ =
                    save_discover_cache_at_path(&db_path_owned, category, page, &items_to_cache);
            })
            .await;
            Ok(res)
        }
        Ok(empty_res) => {
            if let Some(mut cached_items) =
                load_discover_cache_async(db_path, category, page).await
            {
                hydrate_items_from_ratings_db(&mut cached_items, db_path);
                return Ok(PaginatedResults {
                    items: cached_items,
                    page: page.max(1),
                    total_pages: page.max(1),
                });
            }
            Ok(empty_res)
        }
        Err(err) => {
            if let Some(mut cached_items) =
                load_discover_cache_async(db_path, category, page).await
            {
                hydrate_items_from_ratings_db(&mut cached_items, db_path);
                return Ok(PaginatedResults {
                    items: cached_items,
                    page: page.max(1),
                    total_pages: page.max(1),
                });
            }
            Err(err)
        }
    }
}

pub fn hydrate_items_from_ratings_db(items: &mut [MediaItem], db_path: &Path) {
    let ids: Vec<String> = items
        .iter()
        .filter(|it| !it.imdb_id.trim().is_empty() && it.imdb_rating <= 0.0)
        .map(|it| it.imdb_id.clone())
        .collect();
    if ids.is_empty() {
        return;
    }
    let Ok(ratings) = lookup_imdb_ratings_at_path(db_path, &ids) else {
        return;
    };
    for item in items {
        if item.imdb_rating <= 0.0 {
            if let Some(&(avg, _)) = ratings.get(item.imdb_id.trim()) {
                item.imdb_rating = round_one_decimal(avg);
                item.data_source = "IMDb".to_string();
            }
        }
    }
}

/// Apply primary IMDb / OMDb details cleanly onto `target`.
pub fn merge_imdb_details(target: &mut MediaItem, imdb: &MediaItem) {
    if !imdb.imdb_id.is_empty() {
        target.imdb_id = imdb.imdb_id.clone();
    }
    if !imdb.title.is_empty() {
        target.title = imdb.title.clone();
    }
    if !imdb.original_title.is_empty() {
        target.original_title = imdb.original_title.clone();
    }
    if !imdb.overview.trim().is_empty() {
        target.overview = imdb.overview.clone();
    }
    if !imdb.release_year.is_empty() {
        target.release_year = imdb.release_year.clone();
    }
    if !imdb.poster_path.is_empty() {
        target.poster_path = imdb.poster_path.clone();
    }
    if imdb.imdb_rating > 0.0 {
        target.imdb_rating = imdb.imdb_rating;
    }
    if !imdb.genres.is_empty() {
        target.genres = imdb.genres.clone();
    }
    if imdb.runtime > 0 {
        target.runtime = imdb.runtime;
    }
    if imdb.total_seasons > 0 {
        target.total_seasons = imdb.total_seasons;
    }
    if imdb.total_episodes > 0 {
        target.total_episodes = imdb.total_episodes;
    }
    if !imdb.cast.is_empty() {
        target.cast = imdb.cast.clone();
    }
    if imdb.rotten_tomatoes.is_some() {
        target.rotten_tomatoes = imdb.rotten_tomatoes.clone();
    }
    if imdb.metacritic_score.is_some() {
        target.metacritic_score = imdb.metacritic_score.clone();
    }
    target.is_anime = target.is_anime || imdb.is_anime;
    target.data_source = "IMDb".to_string();
}

/// Fill only missing core fields from keyless IMDb JSON-LD scraping without overwriting
/// official dataset ratings or OMDb critic scores.
pub fn fill_missing_imdb_details(target: &mut MediaItem, fallback: &MediaItem) {
    if target.title.is_empty() && !fallback.title.is_empty() {
        target.title = fallback.title.clone();
    }
    if target.overview.trim().is_empty() && !fallback.overview.trim().is_empty() {
        target.overview = fallback.overview.clone();
    }
    if target.release_year.is_empty() && !fallback.release_year.is_empty() {
        target.release_year = fallback.release_year.clone();
    }
    if target.poster_path.is_empty() && !fallback.poster_path.is_empty() {
        target.poster_path = fallback.poster_path.clone();
    }
    if target.imdb_rating <= 0.0 && fallback.imdb_rating > 0.0 {
        target.imdb_rating = fallback.imdb_rating;
    }
    if target.genres.is_empty() && !fallback.genres.is_empty() {
        target.genres = fallback.genres.clone();
    }
    if target.runtime <= 0 && fallback.runtime > 0 {
        target.runtime = fallback.runtime;
    }
    if target.total_seasons <= 0 && fallback.total_seasons > 0 {
        target.total_seasons = fallback.total_seasons;
    }
    if target.total_episodes <= 0 && fallback.total_episodes > 0 {
        target.total_episodes = fallback.total_episodes;
    }
    if target.cast.is_empty() && !fallback.cast.is_empty() {
        target.cast = fallback.cast.clone();
    }
    if target.data_source.is_empty() {
        target.data_source = "IMDb".to_string();
    }
}

/// Enrich ONLY missing secondary assets from TMDB (`backdrop_path`, `trailer_url`, `watch_providers`,
/// missing cast portraits) WITHOUT overwriting IMDb's `title`, `overview`, `genres`, `runtime`,
/// `release_year`, or `imdb_rating`.
pub fn merge_tmdb_secondary_assets(target: &mut MediaItem, tmdb: &MediaItem) {
    if target.imdb_id.is_empty() && !tmdb.imdb_id.is_empty() {
        target.imdb_id = tmdb.imdb_id.clone();
    }
    if tmdb.tmdb_id > 0 {
        target.tmdb_id = tmdb.tmdb_id;
    }
    if tmdb.tmdb_rating > 0.0 {
        target.tmdb_rating = tmdb.tmdb_rating;
    }
    if target.backdrop_path.is_empty() && !tmdb.backdrop_path.is_empty() {
        target.backdrop_path = tmdb.backdrop_path.clone();
    }
    if target.poster_path.is_empty() && !tmdb.poster_path.is_empty() {
        target.poster_path = tmdb.poster_path.clone();
    }
    if target.tagline.is_empty() && !tmdb.tagline.is_empty() {
        target.tagline = tmdb.tagline.clone();
    }
    if target.original_title.is_empty() && !tmdb.original_title.is_empty() {
        target.original_title = tmdb.original_title.clone();
    }
    // Fill core metadata from TMDB ONLY if IMDb / OMDb did not supply it
    if target.title.is_empty() && !tmdb.title.is_empty() {
        target.title = tmdb.title.clone();
    }
    if target.overview.is_empty() && !tmdb.overview.is_empty() {
        target.overview = tmdb.overview.clone();
    }
    if target.release_year.is_empty() && !tmdb.release_year.is_empty() {
        target.release_year = tmdb.release_year.clone();
    }
    if target.genres.is_empty() && !tmdb.genres.is_empty() {
        target.genres = tmdb.genres.clone();
    }
    if target.runtime == 0 && tmdb.runtime > 0 {
        target.runtime = tmdb.runtime;
    }
    if target.total_seasons == 0 && tmdb.total_seasons > 0 {
        target.total_seasons = tmdb.total_seasons;
    }
    if target.total_episodes == 0 && tmdb.total_episodes > 0 {
        target.total_episodes = tmdb.total_episodes;
    }

    // Fill missing cast portraits/characters without replacing IMDb cast
    if target.cast.is_empty() {
        target.cast = tmdb.cast.clone();
    } else if !tmdb.cast.is_empty() {
        let tmdb_by_name: HashMap<String, &crate::models::CastMember> = tmdb
            .cast
            .iter()
            .map(|c| (c.name.trim().to_ascii_lowercase(), c))
            .collect();
        for member in &mut target.cast {
            if let Some(tmdb_member) = tmdb_by_name.get(&member.name.trim().to_ascii_lowercase()) {
                if member.profile_path.is_empty() && !tmdb_member.profile_path.is_empty() {
                    member.profile_path = tmdb_member.profile_path.clone();
                }
                if member.character.is_empty() && !tmdb_member.character.is_empty() {
                    member.character = tmdb_member.character.clone();
                }
            }
        }
    }

    if target.trailer_url.is_none() && tmdb.trailer_url.is_some() {
        target.trailer_url = tmdb.trailer_url.clone();
    }
    if target.watch_providers.is_none() && tmdb.watch_providers.is_some() {
        target.watch_providers = tmdb.watch_providers.clone();
    }
    target.is_anime = target.is_anime || tmdb.is_anime;
    target.data_source =
        if target.imdb_rating > 0.0 || (!target.imdb_id.is_empty() && target.tmdb_rating <= 0.0) {
            "IMDb".to_string()
        } else {
            "TMDB Fallback".to_string()
        };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::CastMember;

    #[test]
    fn tmdb_enrichment_never_overwrites_imdb_core_metadata() {
        let mut imdb_item = MediaItem {
            imdb_id: "tt0903747".to_string(),
            tmdb_id: 0,
            media_type: "tv".to_string(),
            is_anime: false,
            title: "Breaking Bad (IMDb)".to_string(),
            original_title: "Breaking Bad".to_string(),
            tagline: String::new(),
            overview: "IMDb synopsis.".to_string(),
            release_year: "2008".to_string(),
            poster_path: "https://m.media-amazon.com/imdb_poster.jpg".to_string(),
            backdrop_path: String::new(),
            imdb_rating: 9.5,
            tmdb_rating: 0.0,
            data_source: "IMDb".to_string(),
            genres: vec!["Crime".to_string(), "Drama".to_string()],
            runtime: 45,
            total_seasons: 5,
            total_episodes: 62,
            cast: vec![CastMember {
                id: 0,
                name: "Bryan Cranston".to_string(),
                character: "Walter White".to_string(),
                profile_path: String::new(),
            }],
            trailer_url: None,
            watch_providers: None,
            rotten_tomatoes: Some("96%".to_string()),
            metacritic_score: Some("87/100".to_string()),
        };

        let tmdb_item = MediaItem {
            imdb_id: "tt0903747".to_string(),
            tmdb_id: 1396,
            media_type: "tv".to_string(),
            is_anime: false,
            title: "Breaking Bad (TMDB)".to_string(),
            original_title: "Breaking Bad Original".to_string(),
            tagline: "Change the equation.".to_string(),
            overview: "TMDB synopsis should not overwrite IMDb.".to_string(),
            release_year: "2009".to_string(),
            poster_path: "/tmdb_poster.jpg".to_string(),
            backdrop_path: "/tmdb_backdrop.jpg".to_string(),
            imdb_rating: 0.0,
            tmdb_rating: 8.9,
            data_source: "TMDB Fallback".to_string(),
            genres: vec!["Thriller".to_string()],
            runtime: 50,
            total_seasons: 6,
            total_episodes: 63,
            cast: vec![CastMember {
                id: 17419,
                name: "Bryan Cranston".to_string(),
                character: "Heisenberg".to_string(),
                profile_path: "/bryan.jpg".to_string(),
            }],
            trailer_url: Some("https://www.youtube.com/watch?v=123".to_string()),
            watch_providers: None,
            rotten_tomatoes: None,
            metacritic_score: None,
        };

        merge_tmdb_secondary_assets(&mut imdb_item, &tmdb_item);

        assert_eq!(imdb_item.title, "Breaking Bad (IMDb)");
        assert_eq!(imdb_item.overview, "IMDb synopsis.");
        assert_eq!(imdb_item.release_year, "2008");
        assert_eq!(imdb_item.imdb_rating, 9.5);
        assert_eq!(imdb_item.rotten_tomatoes.as_deref(), Some("96%"));
        assert_eq!(imdb_item.genres, vec!["Crime", "Drama"]);
        assert_eq!(imdb_item.runtime, 45);
        assert_eq!(
            imdb_item.poster_path,
            "https://m.media-amazon.com/imdb_poster.jpg"
        );
        assert_eq!(imdb_item.data_source, "IMDb");

        assert_eq!(imdb_item.tmdb_id, 1396);
        assert_eq!(imdb_item.backdrop_path, "/tmdb_backdrop.jpg");
        assert_eq!(
            imdb_item.trailer_url.as_deref(),
            Some("https://www.youtube.com/watch?v=123")
        );
        assert_eq!(imdb_item.cast[0].profile_path, "/bryan.jpg");
        assert_eq!(imdb_item.cast[0].character, "Walter White");
    }

    #[test]
    fn resilient_http_retry_and_user_friendly_error_formatting() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        // 1. Slow/hanging server that never responds -> retries 3 times cleanly with timeout message
        let slow_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let slow_addr = slow_listener.local_addr().unwrap();
        let slow_hits = Arc::new(AtomicUsize::new(0));
        let slow_hits_bg = slow_hits.clone();
        let slow_task = tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((sock, _)) = slow_listener.accept().await {
                slow_hits_bg.fetch_add(1, Ordering::SeqCst);
                held.push(sock);
                if slow_hits_bg.load(Ordering::SeqCst) >= 3 {
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    break;
                }
            }
        });

        let fast_timeout_client = resilient_client_builder()
            .connect_timeout(Duration::from_secs(2))
            .timeout(Duration::from_millis(80))
            .build()
            .unwrap();
        let slow_url = format!("http://{slow_addr}/discover");
        let timeout_err = send_with_retry(|| fast_timeout_client.get(&slow_url))
            .await
            .expect_err("hanging server should return timeout error");
        let _ = slow_task.await;

        assert_eq!(slow_hits.load(Ordering::SeqCst), 3);
        assert_eq!(
            timeout_err,
            "Connection timed out while fetching titles. Your network speed appears slower than usual—click Retry to try again."
        );
        assert!(!timeout_err.contains("error sending request for url"));

        // 2. Unbound localhost port -> clean user-friendly connect error message
        let closed_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let closed_addr = closed_listener.local_addr().unwrap();
        drop(closed_listener);
        let closed_url = format!("http://{closed_addr}/discover");
        let connect_client = resilient_client_builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let conn_err = connect_client
            .get(&closed_url)
            .send()
            .await
            .map_err(|e| format_reqwest_error(&e))
            .expect_err("closed port should fail to connect");
        assert_eq!(
            conn_err,
            "Unable to reach the metadata server. Check your internet connection and click Retry."
        );
        assert!(!conn_err.contains("127.0.0.1"));

        // 3. Transient 503 gateway twice, then 200 OK on 3rd attempt
        let flaky_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let flaky_addr = flaky_listener.local_addr().unwrap();
        let flaky_hits = Arc::new(AtomicUsize::new(0));
        let flaky_hits_bg = flaky_hits.clone();
        let flaky_task = tokio::spawn(async move {
            for attempt in 0..3 {
                let (mut sock, _) = flaky_listener.accept().await.unwrap();
                flaky_hits_bg.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 512];
                let _ = sock.read(&mut buf).await;
                let resp = if attempt < 2 {
                    "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                } else {
                    "HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}"
                };
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });

        let flaky_url = format!("http://{flaky_addr}/flaky");
        let resp = send_with_retry(|| fast_timeout_client.get(&flaky_url))
            .await
            .expect("transient 503 should recover on 3rd attempt");
        let _ = flaky_task.await;
        assert_eq!(flaky_hits.load(Ordering::SeqCst), 3);
        assert_eq!(resp.status().as_u16(), 200);
        });
    }

    #[test]
    fn discover_fallback_uses_sqlite_cache_when_live_fails_and_errors_when_both_empty() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
        let tmp_db = std::env::temp_dir().join(format!(
            "cinevault_discover_fallback_test_{}.db",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&tmp_db);

        let timeout_msg = "Connection timed out while fetching titles. Your network speed appears slower than usual—click Retry to try again.";

        // When both live and cache are empty -> surface the friendly error
        let err_empty = finalize_discover_with_cache(
            Err(timeout_msg.to_string()),
            MediaCategory::Movies,
            1,
            &tmp_db,
        )
        .await
        .expect_err("should fail when both live request and cache are empty");
        assert_eq!(err_empty, timeout_msg);

        // Save a live response -> populates SQLite discover_cache
        let sample = vec![MediaItem {
            imdb_id: "tt0111161".to_string(),
            tmdb_id: 278,
            media_type: "movie".to_string(),
            is_anime: false,
            title: "The Shawshank Redemption".to_string(),
            original_title: "The Shawshank Redemption".to_string(),
            tagline: String::new(),
            overview: "Hope can set you free.".to_string(),
            release_year: "1994".to_string(),
            poster_path: "https://example.com/poster.jpg".to_string(),
            backdrop_path: String::new(),
            imdb_rating: 9.3,
            tmdb_rating: 8.7,
            data_source: "IMDb".to_string(),
            genres: vec!["Drama".to_string()],
            runtime: 142,
            total_seasons: 0,
            total_episodes: 0,
            cast: Vec::new(),
            trailer_url: None,
            watch_providers: None,
            rotten_tomatoes: None,
            metacritic_score: None,
        }];
        let live_ok = Ok(PaginatedResults {
            items: sample.clone(),
            page: 1,
            total_pages: 3,
        });
        let saved = finalize_discover_with_cache(live_ok, MediaCategory::Movies, 1, &tmp_db)
            .await
            .expect("live discover should succeed");
        assert_eq!(saved.items, sample);

        // Subsequent offline/timeout failure returns cached items instead of surfacing error banner
        let cached = finalize_discover_with_cache(
            Err(timeout_msg.to_string()),
            MediaCategory::Movies,
            1,
            &tmp_db,
        )
        .await
        .expect("cached feed should serve seamlessly when network fails");
        assert_eq!(cached.items.len(), 1);
        assert_eq!(cached.items[0].title, "The Shawshank Redemption");

        let _ = std::fs::remove_file(&tmp_db);
        });
    }

    #[test]
    fn fill_missing_imdb_details_preserves_dataset_rating_and_fills_plot_genres_runtime() {
        let mut base = MediaItem {
            imdb_id: "tt33764258".to_string(),
            tmdb_id: 0,
            media_type: "movie".to_string(),
            is_anime: false,
            title: "The Odyssey".to_string(),
            original_title: String::new(),
            tagline: String::new(),
            overview: String::new(),
            release_year: "2026".to_string(),
            poster_path: "https://m.media-amazon.com/poster.jpg".to_string(),
            backdrop_path: String::new(),
            imdb_rating: 8.9,
            tmdb_rating: 0.0,
            data_source: "IMDb".to_string(),
            genres: Vec::new(),
            runtime: 0,
            total_seasons: 0,
            total_episodes: 0,
            cast: Vec::new(),
            trailer_url: None,
            watch_providers: None,
            rotten_tomatoes: None,
            metacritic_score: None,
        };

        let json_ld = MediaItem {
            overview: "Epic Greek voyage.".to_string(),
            imdb_rating: 8.4,
            genres: vec!["Action".to_string(), "Adventure".to_string()],
            runtime: 155,
            cast: vec![CastMember {
                id: 0,
                name: "Matt Damon".to_string(),
                character: String::new(),
                profile_path: String::new(),
            }],
            ..base.clone()
        };

        fill_missing_imdb_details(&mut base, &json_ld);
        assert_eq!(base.overview, "Epic Greek voyage.");
        assert_eq!(base.genres, vec!["Action", "Adventure"]);
        assert_eq!(base.runtime, 155);
        assert_eq!(base.cast.len(), 1);
        assert_eq!(base.imdb_rating, 8.9, "keeps official dataset rating");
    }
}
