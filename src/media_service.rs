use crate::db::{
    load_discover_cache_at_path, load_library_item_at_path, load_related_cache_at_path,
    lookup_imdb_ratings_at_path, save_discover_cache_at_path, save_related_cache_at_path,
    set_entry_is_anime_at_path,
};
use crate::imdb::{
    fetch_anilist_banner, fetch_imdb_episode_runtimes, fetch_jikan_anime_details,
    fetch_jikan_discover_by_genre, fetch_jikan_search, fetch_omdb_episode_runtimes,
    fetch_tvmaze_details, fetch_tvmaze_details_with_animation_flag,
    fetch_wikidata_episode_runtime_minutes, fetch_wikidata_tmdb_id, fetch_wikipedia_synopsis,
    fetch_wikipedia_synopsis_and_tmdb_id, genre_anime_titles, genre_movie_titles,
    genre_series_titles, infer_genres_from_seed_titles, is_known_anime_seed_title,
    round_one_decimal, verify_jikan_exact_anime_match, ImdbClient,
};
use crate::models::{AppEvent, MediaCategory, MediaGenre, MediaItem, PaginatedResults};
use crate::tmdb::{install_rustls_provider, TmdbClient};
use crate::trailer_player::{
    fetch_keyless_youtube_trailer, playable_trailer_video_id, supports_inline_trailer,
};
use std::collections::{HashMap, HashSet};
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

    /// Native Discover via IMDb Suggestion JSON + `imdb_ratings` dataset (and Jikan for genre-filtered Anime);
    /// falls back to TMDB only if primary fails/empty AND TMDB key is set.
    /// Persists successful feeds into SQLite `discover_cache` and falls back to cached titles on slow/offline errors.
    #[allow(dead_code)]
    pub async fn discover(
        &self,
        category: MediaCategory,
        genre: MediaGenre,
        page: u32,
        tmdb_api_key: &str,
        db_path: &Path,
    ) -> Result<PaginatedResults, String> {
        self.discover_with_genre(category, genre, page, tmdb_api_key, db_path)
            .await
    }

    pub async fn discover_with_genre(
        &self,
        category: MediaCategory,
        genre: MediaGenre,
        page: u32,
        tmdb_api_key: &str,
        db_path: &Path,
    ) -> Result<PaginatedResults, String> {
        let mut live_result: Option<Result<PaginatedResults, String>> = None;

        // Jikan keyless genre discovery for Anime when a MAL genre ID is available
        if category == MediaCategory::Anime && genre != MediaGenre::All {
            if let Some(mal_id) = genre.jikan_mal_id() {
                if let Ok(mut jikan_res) =
                    fetch_jikan_discover_by_genre(self.imdb.http_client(), mal_id, page).await
                {
                    if !jikan_res.items.is_empty() {
                        self.resolve_missing_imdb_ids(&mut jikan_res.items).await;
                        hydrate_items_from_ratings_db(&mut jikan_res.items, db_path);
                        live_result = Some(Ok(jikan_res));
                    }
                }
            }
        }

        let live_result = match live_result {
            Some(res) => res,
            None => match self
                .imdb
                .fetch_discover_with_genre(category, genre, page, db_path)
                .await
            {
                Ok(mut res) if !res.items.is_empty() => {
                    hydrate_items_from_ratings_db(&mut res.items, db_path);
                    Ok(res)
                }
                Ok(empty_res) => {
                    if !tmdb_api_key.trim().is_empty() {
                        match self
                            .tmdb
                            .discover_with_genre(tmdb_api_key, category, genre, page)
                            .await
                        {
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
                        match self
                            .tmdb
                            .discover_with_genre(tmdb_api_key, category, genre, page)
                            .await
                        {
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
            },
        };

        finalize_discover_with_cache(live_result, category, genre, page, db_path).await
    }

    /// Keyless-first recommendation shelf fetcher for an anchor title & resolved genre.
    /// Uses TMDB `/recommendations` when configured with a `tmdb_id`, supplements with
    /// keyless `discover_with_genre` + extra genre/anchor seeds when fewer than 12 items
    /// (or in keyless mode), filters out the anchor itself, deduplicates, and caches
    /// under isolated `related:{genre.slug()}:v1` keys.
    pub async fn fetch_related_set(
        &self,
        anchor: &MediaItem,
        genre: MediaGenre,
        tmdb_api_key: &str,
        db_path: &Path,
    ) -> Result<Vec<MediaItem>, String> {
        let mut collected: Vec<MediaItem> = Vec::new();
        let mut last_err: Option<String> = None;
        let tmdb_key = tmdb_api_key.trim();

        // 1. Optional TMDB /recommendations when API key & tmdb_id are available
        if !tmdb_key.is_empty() && anchor.tmdb_id > 0 {
            let mtype = if anchor.media_type == "tv" {
                "tv"
            } else {
                "movie"
            };
            match self
                .tmdb
                .fetch_recommendations(tmdb_key, mtype, anchor.tmdb_id)
                .await
            {
                Ok(mut recs) if !recs.is_empty() => {
                    self.resolve_missing_imdb_ids(&mut recs).await;
                    hydrate_items_from_ratings_db(&mut recs, db_path);
                    collected.extend(recs);
                }
                Ok(_) => {}
                Err(e) => last_err = Some(e),
            }
        }

        // 2. Keyless-first (or when TMDB returned < 12 items) mixed-category genre set
        let dedup_count = deduplicate_and_exclude_anchor(collected.clone(), anchor).len();
        if tmdb_key.is_empty() || anchor.tmdb_id <= 0 || dedup_count < 12 {
            match self
                .discover_with_genre(MediaCategory::All, genre, 1, tmdb_key, db_path)
                .await
            {
                Ok(res) => collected.extend(res.items),
                Err(e) => {
                    if last_err.is_none() {
                        last_err = Some(e);
                    }
                }
            }

            // Query extended seed lists (`genre_*_titles`) & secondary `anchor.genres`
            // so newly added titles and multi-genre anchors enrich the shelf.
            let mut extra_seeds: Vec<(String, MediaCategory)> = Vec::new();
            for &title in genre_movie_titles(genre).iter().skip(6) {
                extra_seeds.push((title.to_string(), MediaCategory::Movies));
            }
            for &title in genre_series_titles(genre).iter().skip(6) {
                extra_seeds.push((title.to_string(), MediaCategory::WebSeries));
            }
            for &title in genre_anime_titles(genre).iter().skip(6) {
                extra_seeds.push((title.to_string(), MediaCategory::Anime));
            }

            for raw_genre in &anchor.genres {
                if let Some(sec_genre) = MediaGenre::from_name(raw_genre) {
                    if sec_genre != MediaGenre::All && sec_genre != genre {
                        if let Some(&t) = genre_movie_titles(sec_genre).first() {
                            extra_seeds.push((t.to_string(), MediaCategory::Movies));
                        }
                        if let Some(&t) = genre_series_titles(sec_genre).first() {
                            extra_seeds.push((t.to_string(), MediaCategory::WebSeries));
                        }
                        if let Some(&t) = genre_anime_titles(sec_genre).first() {
                            extra_seeds.push((t.to_string(), MediaCategory::Anime));
                        }
                    }
                }
            }

            if !extra_seeds.is_empty() {
                let mut handles = Vec::with_capacity(extra_seeds.len());
                for (seed, cat) in extra_seeds {
                    let imdb = self.imdb.clone();
                    handles.push(tokio::spawn(async move {
                        let res = imdb.fetch_suggestion_items(&seed, cat).await;
                        (res, cat)
                    }));
                }

                let mut extra_items = Vec::new();
                for handle in handles {
                    if let Ok((Ok(items), cat)) = handle.await {
                        if let Some(mut first) =
                            items.into_iter().find(|it| !it.poster_path.trim().is_empty())
                        {
                            if cat == MediaCategory::Anime {
                                first.is_anime = true;
                            }
                            if first.genres.is_empty() && genre != MediaGenre::All {
                                first.genres.push(genre.label().to_string());
                            }
                            extra_items.push(first);
                        }
                    }
                }
                hydrate_items_from_ratings_db(&mut extra_items, db_path);
                collected.extend(extra_items);
            }
        }

        // 3. Exclude anchor title itself and deduplicate
        let mut final_items = deduplicate_and_exclude_anchor(collected, anchor);

        if !final_items.is_empty() {
            let db_path_owned = db_path.to_path_buf();
            let to_cache = final_items.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let _ = save_related_cache_at_path(&db_path_owned, genre, &to_cache);
            })
            .await;
            return Ok(final_items);
        }

        // 4. Offline / error fallback to isolated `related:{genre.slug()}:v1` cache
        let db_path_owned = db_path.to_path_buf();
        if let Ok(Ok(Some(mut cached))) = tokio::task::spawn_blocking(move || {
            load_related_cache_at_path(&db_path_owned, genre)
        })
        .await
        {
            hydrate_items_from_ratings_db(&mut cached, db_path);
            final_items = deduplicate_and_exclude_anchor(cached, anchor);
            if !final_items.is_empty() {
                return Ok(final_items);
            }
        }

        if let Some(err) = last_err {
            Err(err)
        } else {
            Ok(Vec::new())
        }
    }

    /// Category-grouped recommendation fetcher combining up to the 6 most recently updated
    /// anchors inside `category`, enforcing pool rules (`!is_anime` for Movies/Web Series;
    /// `is_anime` for Anime), excluding only this shelf's own anchor titles (so other
    /// `Watching` items are never unconditionally hidden from Discover), prioritizing shared
    /// genres across 2+ anchors, and round-robin interleaving the remainder.
    pub async fn fetch_related_group(
        &self,
        category: MediaCategory,
        anchors: &[(MediaItem, Vec<MediaGenre>)],
        _all_watching_anchors: &[MediaItem],
        tmdb_api_key: &str,
        db_path: &Path,
    ) -> Result<Vec<MediaItem>, String> {
        let mut per_anchor: Vec<Vec<MediaItem>> = Vec::new();
        let mut anchor_genres: Vec<Vec<MediaGenre>> = Vec::new();
        let mut last_err: Option<String> = None;
        let tmdb_key = tmdb_api_key.trim();

        for (anchor, genres) in anchors.iter().take(6) {
            let primary_genre = genres
                .iter()
                .copied()
                .find(|&g| g != MediaGenre::All);

            let items_res = match primary_genre {
                Some(g) => {
                    if category == MediaCategory::Anime {
                        let mut combined = Vec::new();
                        if !tmdb_key.is_empty() && anchor.tmdb_id > 0 {
                            let mtype = if anchor.media_type == "tv" {
                                "tv"
                            } else {
                                "movie"
                            };
                            if let Ok(mut recs) =
                                self.tmdb.fetch_recommendations(tmdb_key, mtype, anchor.tmdb_id).await
                            {
                                recs.retain(|it| it.is_anime);
                                self.resolve_missing_imdb_ids(&mut recs).await;
                                hydrate_items_from_ratings_db(&mut recs, db_path);
                                combined.extend(recs);
                            }
                        }
                        match self
                            .discover_with_genre(MediaCategory::Anime, g, 1, tmdb_key, db_path)
                            .await
                        {
                            Ok(mut res) => {
                                for it in &mut res.items {
                                    it.is_anime = true;
                                }
                                combined.extend(res.items);
                            }
                            Err(e) => {
                                if last_err.is_none() {
                                    last_err = Some(e);
                                }
                            }
                        }
                        if combined.is_empty() {
                            if let Ok(mut res) = self
                                .discover_with_genre(
                                    MediaCategory::Anime,
                                    MediaGenre::All,
                                    1,
                                    tmdb_key,
                                    db_path,
                                )
                                .await
                            {
                                for it in &mut res.items {
                                    it.is_anime = true;
                                }
                                combined.extend(res.items);
                            }
                        }
                        Ok(combined)
                    } else {
                        self.fetch_related_set(anchor, g, tmdb_key, db_path).await
                    }
                }
                None => {
                    let fallback_cat = if category == MediaCategory::Anime {
                        MediaCategory::Anime
                    } else {
                        MediaCategory::All
                    };
                    self.discover_with_genre(fallback_cat, MediaGenre::All, 1, tmdb_key, db_path)
                        .await
                        .map(|mut res| {
                            if fallback_cat == MediaCategory::Anime {
                                for it in &mut res.items {
                                    it.is_anime = true;
                                }
                            }
                            res.items
                        })
                }
            };

            match items_res {
                Ok(list) => {
                    per_anchor.push(list);
                    anchor_genres.push(genres.clone());
                }
                Err(e) => {
                    if last_err.is_none() {
                        last_err = Some(e);
                    }
                }
            }
        }

        let shelf_anchors: Vec<MediaItem> = anchors
            .iter()
            .take(6)
            .map(|(a, _)| a.clone())
            .collect();
        let mut merged = merge_group_recommendations(
            per_anchor,
            &anchor_genres,
            category,
            &shelf_anchors,
        );

        if merged.is_empty() && category == MediaCategory::Anime {
            if let Ok(mut res) = self
                .discover_with_genre(
                    MediaCategory::Anime,
                    MediaGenre::All,
                    1,
                    tmdb_key,
                    db_path,
                )
                .await
            {
                for it in &mut res.items {
                    it.is_anime = true;
                }
                merged = merge_group_recommendations(
                    vec![res.items],
                    &[Vec::new()],
                    MediaCategory::Anime,
                    &shelf_anchors,
                );
            }
        }

        if !merged.is_empty() {
            Ok(merged)
        } else if let Some(err) = last_err {
            Err(err)
        } else {
            Ok(Vec::new())
        }
    }

    /// Lightweight metadata lookup used once when an anchor title has empty `genres`.
    pub async fn resolve_anchor_genres(
        &self,
        mut item: MediaItem,
        tmdb_api_key: &str,
        omdb_api_key: &str,
        db_path: &Path,
    ) -> MediaItem {
        if !item.genres.is_empty() {
            return item;
        }
        if let Some(saved) =
            load_library_item_at_path(db_path, &item.imdb_id, item.tmdb_id, &item.media_type)
        {
            fill_missing_imdb_details(&mut item, &saved);
        }
        if item.genres.is_empty() && item.is_anime {
            if let Some(jikan) =
                fetch_jikan_anime_details(self.imdb.http_client(), &item.title, &item.release_year)
                    .await
            {
                fill_missing_imdb_details(&mut item, &jikan);
            }
        } else if item.genres.is_empty() && item.media_type == "tv" {
            if let Some(tvm) =
                fetch_tvmaze_details(self.imdb.http_client(), &item.imdb_id, &item.title).await
            {
                fill_missing_imdb_details(&mut item, &tvm);
            }
        }
        if item.genres.is_empty() && item.imdb_id.trim().starts_with("tt") {
            if !omdb_api_key.trim().is_empty() {
                if let Ok(imdb_full) = self
                    .imdb
                    .fetch_imdb_details(&item.imdb_id, omdb_api_key, db_path)
                    .await
                {
                    merge_imdb_details(&mut item, &imdb_full);
                }
            }
            if item.genres.is_empty() {
                if let Some(json_ld) = self.imdb.fetch_imdb_json_ld_details(&item.imdb_id).await {
                    fill_missing_imdb_details(&mut item, &json_ld);
                }
            }
        }
        let tmdb_key = tmdb_api_key.trim();
        if item.genres.is_empty() && !tmdb_key.is_empty() {
            let prefer_tv = item.media_type == "tv";
            let target = if item.tmdb_id > 0 {
                Some((item.media_type.clone(), item.tmdb_id))
            } else if !item.imdb_id.trim().is_empty() {
                self.tmdb
                    .find_by_imdb_id_for_type(tmdb_key, &item.imdb_id, prefer_tv)
                    .await
                    .ok()
                    .flatten()
                    .map(|(mtype, tid, _)| (mtype, tid))
            } else {
                None
            };
            if let Some((mtype, tid)) = target {
                if let Ok(tmdb_full) = self.tmdb.details(tmdb_key, &mtype, tid, "US").await {
                    merge_tmdb_secondary_assets(&mut item, &tmdb_full);
                }
            }
        }
        if item.genres.is_empty() {
            let inferred = infer_genres_from_seed_titles(&item.title, item.badge_category());
            if !inferred.is_empty() {
                item.genres = inferred.into_iter().map(|g| g.label().to_string()).collect();
            }
        }
        item
    }

    async fn resolve_missing_imdb_ids(&self, items: &mut [MediaItem]) {
        let mut handles = Vec::new();
        for (idx, item) in items.iter().enumerate() {
            if item.imdb_id.trim().is_empty() && !item.title.trim().is_empty() {
                let imdb = self.imdb.clone();
                let title = item.title.clone();
                let year = item.release_year.clone();
                let is_series = item.media_type == "tv";
                handles.push(tokio::spawn(async move {
                    let resolved = imdb
                        .resolve_imdb_id_by_title(&title, &year, is_series)
                        .await;
                    (idx, resolved)
                }));
            }
        }
        for handle in handles {
            if let Ok((idx, Some(imdb_id))) = handle.await {
                if let Some(item) = items.get_mut(idx) {
                    item.imdb_id = imdb_id;
                }
            }
        }
    }

    async fn enrich_missing_genres_and_filter(
        &self,
        mut items: Vec<MediaItem>,
        category: MediaCategory,
        genre: MediaGenre,
        db_path: &Path,
    ) -> Vec<MediaItem> {
        if genre == MediaGenre::All {
            return items;
        }

        // 1. Check saved SQLite library entries first
        for item in &mut items {
            if item.genres.is_empty() {
                if let Some(saved) = load_library_item_at_path(
                    db_path,
                    &item.imdb_id,
                    item.tmdb_id,
                    &item.media_type,
                ) {
                    if !saved.genres.is_empty() {
                        item.genres = saved.genres;
                    }
                }
            }
        }

        // 2. Concurrently enrich genres for top candidates that still have empty genres
        let mut handles = Vec::new();
        let mut enriched_count = 0usize;
        for (idx, item) in items.iter().enumerate() {
            if !item.genres.is_empty() || enriched_count >= 10 {
                continue;
            }
            enriched_count += 1;
            let imdb = self.imdb.clone();
            let title = item.title.clone();
            let year = item.release_year.clone();
            let imdb_id = item.imdb_id.clone();
            let is_anime = item.is_anime || category == MediaCategory::Anime;
            let is_tv = item.media_type == "tv";
            handles.push(tokio::spawn(async move {
                let mut found_genres: Vec<String> = Vec::new();
                let mut found_anime = is_anime;
                if is_anime {
                    if let Some(jikan) =
                        fetch_jikan_anime_details(imdb.http_client(), &title, &year).await
                    {
                        found_genres = jikan.genres;
                        found_anime = true;
                    }
                } else if is_tv {
                    if let Some(tvm) =
                        fetch_tvmaze_details(imdb.http_client(), &imdb_id, &title).await
                    {
                        found_genres = tvm.genres;
                    }
                }
                if found_genres.is_empty() && imdb_id.trim().starts_with("tt") {
                    if let Some(json_ld) = imdb.fetch_imdb_json_ld_details(&imdb_id).await {
                        found_genres = json_ld.genres;
                        found_anime = found_anime || json_ld.is_anime;
                    }
                }
                (idx, found_genres, found_anime)
            }));
        }

        for handle in handles {
            if let Ok((idx, found_genres, found_anime)) = handle.await {
                if let Some(item) = items.get_mut(idx) {
                    if item.genres.is_empty() && !found_genres.is_empty() {
                        item.genres = found_genres;
                    }
                    item.is_anime = item.is_anime || found_anime;
                }
            }
        }

        items.retain(|item| genre.matches_item(item));
        items
    }

    pub async fn search_with_genre(
        &self,
        query: &str,
        category: MediaCategory,
        genre: MediaGenre,
        page: u32,
        omdb_api_key: &str,
        tmdb_api_key: &str,
        db_path: &Path,
    ) -> Result<PaginatedResults, String> {
        self.search(query, category, genre, page, omdb_api_key, tmdb_api_key, db_path)
            .await
    }

    /// Search IMDb Suggestion JSON + `imdb_ratings` first (with optional OMDb), falling back to TMDB only if IMDb fails or returns zero results.
    pub async fn search(
        &self,
        query: &str,
        category: MediaCategory,
        genre: MediaGenre,
        page: u32,
        omdb_api_key: &str,
        tmdb_api_key: &str,
        db_path: &Path,
    ) -> Result<PaginatedResults, String> {
        let mut res = match self.imdb.search(query, category, page, omdb_api_key).await {
            Ok(mut r) if !r.items.is_empty() => {
                hydrate_items_from_ratings_db(&mut r.items, db_path);
                Ok(r)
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
        }?;

        if genre == MediaGenre::All {
            return Ok(res);
        }

        // For Anime or All when a genre filter is active, supplement with Jikan search (already genre-tagged)
        if matches!(category, MediaCategory::Anime | MediaCategory::All) && page <= 1 {
            if let Ok(mut jikan_items) =
                fetch_jikan_search(self.imdb.http_client(), query, genre.jikan_mal_id()).await
            {
                if !jikan_items.is_empty() {
                    self.resolve_missing_imdb_ids(&mut jikan_items).await;
                    hydrate_items_from_ratings_db(&mut jikan_items, db_path);
                    for ji in jikan_items {
                        let key = ji.unique_key();
                        if !res.items.iter().any(|it| it.unique_key() == key) {
                            res.items.push(ji);
                        }
                    }
                }
            }
        }

        // Secondary "{query} {genre.label()}" IMDb suggestion query if candidate pool is small
        if res.items.len() < 4 && page <= 1 {
            let combined_q = format!("{} {}", query.trim(), genre.label());
            if let Ok(extra) = self.imdb.fetch_suggestion_items(&combined_q, category).await {
                for mut item in extra {
                    if item.genres.is_empty() {
                        item.genres.push(genre.label().to_string());
                    }
                    let key = item.unique_key();
                    if !res.items.iter().any(|it| it.unique_key() == key) {
                        res.items.push(item);
                    }
                }
                hydrate_items_from_ratings_db(&mut res.items, db_path);
            }
        }

        res.items = self
            .enrich_missing_genres_and_filter(res.items, category, genre, db_path)
            .await;
        Ok(res)
    }

    /// Live autocomplete via IMDb Suggestion JSON + `imdb_ratings` first, falling back to TMDB only if needed.
    pub async fn autocomplete(
        &self,
        query: &str,
        category: MediaCategory,
        genre: MediaGenre,
        tmdb_api_key: &str,
        db_path: &Path,
    ) -> Result<Vec<MediaItem>, String> {
        let mut items = match self.imdb.autocomplete(query, category).await {
            Ok(mut items) if !items.is_empty() => {
                hydrate_items_from_ratings_db(&mut items, db_path);
                items
            }
            Ok(empty) => {
                if !tmdb_api_key.trim().is_empty() {
                    self.tmdb
                        .autocomplete(tmdb_api_key, query, category)
                        .await
                        .unwrap_or(empty)
                } else {
                    empty
                }
            }
            Err(err) => {
                if !tmdb_api_key.trim().is_empty() {
                    self.tmdb.autocomplete(tmdb_api_key, query, category).await?
                } else {
                    return Err(err);
                }
            }
        };

        if genre != MediaGenre::All {
            items = self
                .enrich_missing_genres_and_filter(items, category, genre, db_path)
                .await;
            items.truncate(8);
        }

        Ok(items)
    }

    /// Infers whether `item` is Japanese anime strictly from origin-aware metadata:
    /// existing `is_anime` flag -> exact anime seed match -> TVMaze (JP + Animation) ->
    /// TMDB `/find` or `/details` -> OMDb (`Country`/`Language`) -> exact Jikan match
    /// (only when Animation/Anime genre or TVMaze `type == "Animation"` was reported).
    pub async fn infer_is_anime_from_metadata(
        &self,
        item: &MediaItem,
        tmdb_api_key: &str,
        omdb_api_key: &str,
    ) -> bool {
        if item.is_anime {
            return true;
        }
        if is_known_anime_seed_title(&item.title) {
            return true;
        }

        let has_anim_genre = |genres: &[String]| {
            genres
                .iter()
                .any(|g| g.eq_ignore_ascii_case("Animation") || g.eq_ignore_ascii_case("Anime"))
        };
        let mut is_animation_hint = has_anim_genre(&item.genres);

        if item.media_type == "tv" {
            if let Some((tvm, tvm_is_anim_type)) = fetch_tvmaze_details_with_animation_flag(
                self.imdb.http_client(),
                &item.imdb_id,
                &item.title,
            )
            .await
            {
                if tvm.is_anime {
                    return true;
                }
                if tvm_is_anim_type || has_anim_genre(&tvm.genres) {
                    is_animation_hint = true;
                }
            }
        }

        let tmdb_key = tmdb_api_key.trim();
        if !tmdb_key.is_empty() {
            if item.tmdb_id > 0 {
                if let Ok(details) = self
                    .tmdb
                    .details(tmdb_key, &item.media_type, item.tmdb_id, "US")
                    .await
                {
                    if details.is_anime {
                        return true;
                    }
                    if has_anim_genre(&details.genres) {
                        is_animation_hint = true;
                    }
                }
            } else if !item.imdb_id.trim().is_empty() {
                if let Ok(Some((mtype, tid, found))) = self
                    .tmdb
                    .find_by_imdb_id_for_type(tmdb_key, &item.imdb_id, item.media_type == "tv")
                    .await
                {
                    if found.is_anime {
                        return true;
                    }
                    if has_anim_genre(&found.genres) {
                        is_animation_hint = true;
                    }
                    if let Ok(details) = self.tmdb.details(tmdb_key, &mtype, tid, "US").await {
                        if details.is_anime {
                            return true;
                        }
                        if has_anim_genre(&details.genres) {
                            is_animation_hint = true;
                        }
                    }
                }
            }
        }

        let omdb_key = omdb_api_key.trim();
        let imdb_id = item.imdb_id.trim();
        if !omdb_key.is_empty() && imdb_id.starts_with("tt") {
            if let Ok(omdb_item) = self.imdb.fetch_omdb_title_details(omdb_key, imdb_id).await {
                if omdb_item.is_anime {
                    return true;
                }
                if has_anim_genre(&omdb_item.genres) {
                    is_animation_hint = true;
                }
            }
        }

        if is_animation_hint && !item.title.trim().is_empty() {
            return verify_jikan_exact_anime_match(
                self.imdb.http_client(),
                &item.title,
                &item.release_year,
            )
            .await;
        }

        false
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
        let was_anime = current.is_anime;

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

        // 2b. Official IMDb GraphQL per-episode runtimes for episodic Web Series & Anime
        if current.is_episodic()
            && !current.imdb_id.trim().is_empty()
            && has_missing_episode_runtimes(&current)
        {
            if let Some((counts, runtimes)) = fetch_imdb_episode_runtimes(
                self.imdb.http_client(),
                &current.imdb_id,
                current.effective_total_seasons(),
            )
            .await
            {
                merge_episode_runtimes(&mut current, &counts, &runtimes, true);
                enriched_early = true;
            }
        }

        // 3. Keyless Jikan (Anime) or TVMaze (Web Series) lookup for overview, genres, runtime, episodes, cast
        let mut tvmaze_slot_fallback: Option<(Vec<i32>, Vec<Vec<i32>>, i32)> = None;
        if current.is_anime
            && (current.overview.trim().is_empty()
                || current.genres.is_empty()
                || current.runtime <= 0
                || current.total_episodes <= 0
                || current.season_episode_counts.is_empty()
                || has_missing_episode_runtimes(&current))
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
            if has_missing_episode_runtimes(&current) && !current.imdb_id.trim().is_empty() {
                if let Some(mut tvmaze_item) =
                    fetch_tvmaze_details(self.imdb.http_client(), &current.imdb_id, &current.title)
                        .await
                {
                    if is_uniform_broadcast_slot_runtimes(&tvmaze_item.season_episode_runtimes) {
                        let slot_rt = if tvmaze_item.runtime == 60 || tvmaze_item.runtime == 30 {
                            let r = tvmaze_item.runtime;
                            tvmaze_item.runtime = 0;
                            r
                        } else {
                            0
                        };
                        tvmaze_slot_fallback = Some((
                            tvmaze_item.season_episode_counts.clone(),
                            std::mem::take(&mut tvmaze_item.season_episode_runtimes),
                            slot_rt,
                        ));
                    }
                    fill_missing_imdb_details(&mut current, &tvmaze_item);
                    enriched_early = true;
                }
            }
        } else if !current.is_anime
            && current.media_type == "tv"
            && (current.overview.trim().is_empty()
                || current.genres.is_empty()
                || current.runtime <= 0
                || current.cast.is_empty()
                || current.season_episode_counts.is_empty()
                || has_missing_episode_runtimes(&current))
        {
            if let Some(mut tvmaze_item) =
                fetch_tvmaze_details(self.imdb.http_client(), &current.imdb_id, &current.title)
                    .await
            {
                if is_uniform_broadcast_slot_runtimes(&tvmaze_item.season_episode_runtimes) {
                    let slot_rt = if tvmaze_item.runtime == 60 || tvmaze_item.runtime == 30 {
                        let r = tvmaze_item.runtime;
                        tvmaze_item.runtime = 0;
                        r
                    } else {
                        0
                    };
                    tvmaze_slot_fallback = Some((
                        tvmaze_item.season_episode_counts.clone(),
                        std::mem::take(&mut tvmaze_item.season_episode_runtimes),
                        slot_rt,
                    ));
                }
                fill_missing_imdb_details(&mut current, &tvmaze_item);
                enriched_early = true;
            }
        }

        // 3b. OMDb per-season episode runtime fallback if OMDB_API_KEY is present and gaps/slots remain
        if current.is_episodic()
            && !omdb_api_key.trim().is_empty()
            && !current.imdb_id.trim().is_empty()
            && has_missing_episode_runtimes(&current)
        {
            if let Some((counts, runtimes)) = fetch_omdb_episode_runtimes(
                self.imdb.http_client(),
                omdb_api_key,
                &current.imdb_id,
                current.effective_total_seasons(),
            )
            .await
            {
                merge_episode_runtimes(&mut current, &counts, &runtimes, true);
                enriched_early = true;
            }
        }

        // 4. Universal keyless Wikidata (P345) + Wikipedia Summary API fallback for Movies, Web Series, and Anime
        if current.overview.trim().is_empty() {
            let (wiki_synopsis, wikidata_tmdb_id) = fetch_wikipedia_synopsis_and_tmdb_id(
                self.imdb.http_client(),
                &current.imdb_id,
                &current.title,
                &current.release_year,
                current.media_type == "tv",
                current.is_anime,
            )
            .await;
            if let Some(synopsis) = wiki_synopsis {
                let trimmed = synopsis.trim();
                if !trimmed.is_empty() {
                    current.overview = trimmed.to_string();
                    enriched_early = true;
                }
            }
            if current.tmdb_id <= 0 {
                if let Some(tid) = wikidata_tmdb_id.filter(|&id| id > 0) {
                    current.tmdb_id = tid;
                    enriched_early = true;
                }
            }
        }

        if enriched_early {
            if !supports_inline_trailer(&current) {
                current.trailer_url = None;
            }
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
            } else if current.imdb_id.trim().starts_with("tt") {
                self.tmdb
                    .find_by_imdb_id_for_type(tmdb_key, &current.imdb_id, prefer_tv)
                    .await
                    .map(|opt| opt.map(|(mtype, tid, _)| (mtype, tid)))
            } else {
                Ok(None)
            };

            if let Ok(Some((tmdb_type, tmdb_id))) = tmdb_target {
                if current.tmdb_id <= 0 && tmdb_id > 0 {
                    current.tmdb_id = tmdb_id;
                }
                if let Ok(tmdb_full) = self.tmdb.details(tmdb_key, &tmdb_type, tmdb_id, region).await
                {
                    merge_tmdb_secondary_assets(&mut current, &tmdb_full);
                    if tmdb_type == "tv" && has_missing_episode_runtimes(&current) {
                        let (counts, runtimes) = self
                            .tmdb
                            .fetch_tv_season_episode_runtimes(
                                tmdb_key,
                                tmdb_id,
                                current.effective_total_seasons(),
                            )
                            .await;
                        merge_episode_runtimes(&mut current, &counts, &runtimes, true);
                    }
                }
            }
        }

        // 5a-pre. Keyless Wikidata P4947/P4983 fallback when tmdb_id is still missing
        if current.tmdb_id <= 0 && current.imdb_id.trim().starts_with("tt") {
            if let Some(wd_tmdb_id) = fetch_wikidata_tmdb_id(
                self.imdb.http_client(),
                &current.imdb_id,
                current.is_episodic(),
            )
            .await
            {
                current.tmdb_id = wd_tmdb_id;
            }
        }

        // 5a. If TVMaze / OMDb / TMDB flipped `is_anime` from `false` to `true`, backfill SQLite
        // and enrich missing overview / genres / episode counts from Jikan.
        if !was_anime && current.is_anime {
            let db_path_owned = db_path.to_path_buf();
            let imdb_id_owned = current.imdb_id.clone();
            let tmdb_id = current.tmdb_id;
            let media_type_owned = current.media_type.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let _ = set_entry_is_anime_at_path(
                    &db_path_owned,
                    &imdb_id_owned,
                    tmdb_id,
                    &media_type_owned,
                    true,
                );
            })
            .await;
            if current.overview.trim().is_empty()
                || current.genres.is_empty()
                || current.total_episodes <= 0
            {
                if let Some(jikan_item) = fetch_jikan_anime_details(
                    self.imdb.http_client(),
                    &current.title,
                    &current.release_year,
                )
                .await
                {
                    fill_missing_imdb_details(&mut current, &jikan_item);
                }
            }
            let _ = tx.send(AppEvent::AnchorAnimeDetected {
                imdb_id: current.imdb_id.clone(),
                tmdb_id: current.tmdb_id,
                media_type: current.media_type.clone(),
                is_anime: true,
            });
        }

        // 5b. Keyless Wikidata P2047 (commercial-free duration) fallback when IMDb/OMDb/TMDB failed or only 60/30m slot exists
        if current.is_episodic()
            && !current.imdb_id.trim().is_empty()
            && has_missing_episode_runtimes(&current)
        {
            if let Some(mins) =
                fetch_wikidata_episode_runtime_minutes(self.imdb.http_client(), &current.imdb_id)
                    .await
            {
                let secs = mins.saturating_mul(60);
                let counts_ref = if !current.season_episode_counts.is_empty() {
                    current.season_episode_counts.clone()
                } else {
                    let total_s = current.effective_total_seasons().max(1);
                    let total_e = current.total_episodes.max(1);
                    let per_s = (total_e / total_s).max(1);
                    vec![per_s; total_s as usize]
                };
                let runtimes: Vec<Vec<i32>> = counts_ref
                    .iter()
                    .map(|&ep_count| vec![secs; ep_count.max(0) as usize])
                    .collect();
                merge_episode_runtimes(&mut current, &[], &runtimes, true);
                current.runtime = mins;
            }
        }

        // Last resort: if no commercial-free source returned positive runtimes, apply TVMaze slot runtimes
        if current.is_episodic() && current.season_episode_runtimes.is_empty() {
            if let Some((fb_counts, fb_runtimes, fb_runtime)) = tvmaze_slot_fallback {
                merge_episode_runtimes(&mut current, &fb_counts, &fb_runtimes, false);
                if current.runtime <= 0 && fb_runtime > 0 {
                    current.runtime = fb_runtime;
                }
            }
        }

        // 5b. Keyless YouTube trailer lookup strictly for Movies only (never Web Series or Anime)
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
        if !supports_inline_trailer(&current) {
            current.trailer_url = None;
        }

        // 6. Emit final enriched item (with synopsis, genres, runtime, and Movie trailer if available)
        let _ = tx.send(AppEvent::DetailsLoaded {
            req_id,
            is_final: true,
            result: Ok(current),
        });
        ctx.request_repaint();
    }

    /// Lightweight background enrichment for Spotlight hero items missing synopsis or widescreen backdrop.
    pub async fn enrich_spotlight_item(
        &self,
        base_item: MediaItem,
        tmdb_api_key: &str,
        omdb_api_key: &str,
        db_path: &Path,
    ) -> MediaItem {
        let mut current = base_item;
        let tmdb_key = tmdb_api_key.trim();

        if let Some(saved) =
            load_library_item_at_path(db_path, &current.imdb_id, current.tmdb_id, &current.media_type)
        {
            fill_missing_imdb_details(&mut current, &saved);
        }

        if current.overview.trim().is_empty() && !current.imdb_id.trim().is_empty() {
            if let Ok(imdb_full) = self
                .imdb
                .fetch_imdb_details(&current.imdb_id, omdb_api_key, db_path)
                .await
            {
                merge_imdb_details(&mut current, &imdb_full);
            }
        }

        if current.overview.trim().is_empty() {
            if current.is_anime {
                if let Some(jikan_item) = fetch_jikan_anime_details(
                    self.imdb.http_client(),
                    &current.title,
                    &current.release_year,
                )
                .await
                {
                    fill_missing_imdb_details(&mut current, &jikan_item);
                }
            } else if current.media_type == "tv" {
                if let Some(tvmaze_item) =
                    fetch_tvmaze_details(self.imdb.http_client(), &current.imdb_id, &current.title)
                        .await
                {
                    fill_missing_imdb_details(&mut current, &tvmaze_item);
                }
            }
        }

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
                }
            }
        }

        if current.is_anime && current.backdrop_path.trim().is_empty() {
            if let Some(banner_url) =
                fetch_anilist_banner(self.imdb.http_client(), &current.title).await
            {
                current.backdrop_path = banner_url;
            }
        }

        if !tmdb_key.is_empty() && (current.backdrop_path.trim().is_empty() || current.overview.trim().is_empty()) {
            let prefer_tv = current.media_type == "tv";
            let tmdb_target = if current.tmdb_id > 0 {
                Some((current.media_type.clone(), current.tmdb_id))
            } else if !current.imdb_id.trim().is_empty() {
                self.tmdb
                    .find_by_imdb_id_for_type(tmdb_key, &current.imdb_id, prefer_tv)
                    .await
                    .ok()
                    .flatten()
                    .map(|(mtype, tid, _)| (mtype, tid))
            } else {
                None
            };
            if let Some((tmdb_type, tmdb_id)) = tmdb_target {
                if let Ok(tmdb_full) = self.tmdb.details(tmdb_key, &tmdb_type, tmdb_id, "US").await {
                    merge_tmdb_secondary_assets(&mut current, &tmdb_full);
                }
            }
        }

        current
    }

    /// Transient, keyless-first waterfall to resolve a clean 16:9 hero backdrop URL:
    /// 1. TMDB textless `w1280` backdrop (when TMDB key is configured)
    /// 2. Keyless MetaHub `image/*` background -> Cinemeta `meta.background` (for valid `tt...` IMDb IDs)
    /// 3. Distinct existing `backdrop_path` (or AniList banner for Anime) if it isn't a poster duplicate.
    pub async fn resolve_clean_hero_backdrop(
        &self,
        item: &MediaItem,
        tmdb_api_key: &str,
        cache_dir: &Path,
    ) -> Option<String> {
        let tmdb_key = tmdb_api_key.trim();
        let imdb_id = item.imdb_id.trim();

        // Priority 1: TMDB clean textless backdrops
        if !tmdb_key.is_empty() {
            let prefer_tv = item.media_type == "tv";
            let tmdb_target = if item.tmdb_id > 0 {
                Some((item.media_type.clone(), item.tmdb_id))
            } else if !imdb_id.is_empty() {
                self.tmdb
                    .find_by_imdb_id_for_type(tmdb_key, imdb_id, prefer_tv)
                    .await
                    .ok()
                    .flatten()
                    .map(|(mtype, tid, _)| (mtype, tid))
            } else {
                None
            };
            if let Some((mtype, tid)) = tmdb_target {
                if let Ok(Some(url)) = self
                    .tmdb
                    .fetch_clean_backdrop(tmdb_key, &mtype, tid)
                    .await
                {
                    if has_distinct_backdrop(&url, &item.poster_path) {
                        return Some(url);
                    }
                }
            }
        }

        // Priority 2: Keyless MetaHub & Cinemeta for valid IMDb IDs
        if imdb_id.starts_with("tt") {
            let metahub_url = format!("https://images.metahub.space/background/medium/{imdb_id}/img");
            if let Ok(resp) = self
                .imdb
                .http_client()
                .get(&metahub_url)
                .header(reqwest::header::ACCEPT, "image/*")
                .timeout(Duration::from_secs(5))
                .send()
                .await
            {
                let ct = resp
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_string);
                if validate_metahub_response_meta(resp.status(), ct.as_deref()) {
                    if let Ok(bytes) = resp.bytes().await {
                        if !bytes.is_empty() && image::guess_format(&bytes).is_ok() {
                            let disk_path =
                                crate::image_cache::disk_cache_path(cache_dir, "w1280", &metahub_url);
                            let bytes_vec = bytes.to_vec();
                            let _ = tokio::task::spawn_blocking(move || {
                                if let Some(parent) = disk_path.parent() {
                                    let _ = std::fs::create_dir_all(parent);
                                }
                                let _ = std::fs::write(&disk_path, &bytes_vec);
                            })
                            .await;
                            return Some(metahub_url);
                        }
                    }
                }
            }

            let kind = cinemeta_media_kind(&item.media_type);
            let cinemeta_url = format!("https://v3-cinemeta.strem.io/meta/{kind}/{imdb_id}.json");
            if let Ok(resp) = self
                .imdb
                .http_client()
                .get(&cinemeta_url)
                .timeout(Duration::from_secs(5))
                .send()
                .await
            {
                if resp.status().is_success() {
                    if let Ok(json) = resp.json::<serde_json::Value>().await {
                        if let Some(bg) = parse_cinemeta_background(&json, &item.poster_path) {
                            return Some(bg);
                        }
                    }
                }
            }
        }

        // Priority 3: Distinct existing backdrop or AniList banner for Anime
        if has_distinct_backdrop(&item.backdrop_path, &item.poster_path) {
            return Some(item.backdrop_path.trim().to_string());
        }
        if item.is_anime && !item.title.trim().is_empty() {
            if let Some(banner_url) =
                fetch_anilist_banner(self.imdb.http_client(), &item.title).await
            {
                if has_distinct_backdrop(&banner_url, &item.poster_path) {
                    return Some(banner_url);
                }
            }
        }

        None
    }
}

pub fn hero_backdrop_identity_key(item: &MediaItem) -> String {
    let imdb = item.imdb_id.trim();
    if !imdb.is_empty() {
        imdb.to_ascii_lowercase()
    } else {
        format!("{}:{}", item.media_type.trim(), item.tmdb_id)
    }
}

pub fn normalize_image_identity_url(url: &str) -> String {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let no_frag = trimmed.split('#').next().unwrap_or(trimmed);
    let no_query = no_frag.split('?').next().unwrap_or(no_frag).trim();
    let lower = no_query.to_ascii_lowercase();

    if lower.contains("m.media-amazon.com") {
        if let Some(idx) = lower.rfind("_v1_") {
            let tail = &lower[idx..];
            if !tail.contains('/') {
                return lower[..idx].trim_end_matches('.').to_string();
            }
        }
    }

    if let Some(tp_idx) = lower.find("image.tmdb.org/t/p/") {
        let rest = &lower[tp_idx + "image.tmdb.org/t/p/".len()..];
        if let Some(slash_idx) = rest.find('/') {
            return rest[slash_idx..].to_string();
        }
    }

    lower
}

pub fn has_distinct_backdrop(backdrop: &str, poster: &str) -> bool {
    let b = backdrop.trim();
    if b.is_empty() {
        return false;
    }
    let p = poster.trim();
    if p.is_empty() {
        return true;
    }
    normalize_image_identity_url(b) != normalize_image_identity_url(p)
}

pub fn validate_metahub_response_meta(
    status: reqwest::StatusCode,
    content_type: Option<&str>,
) -> bool {
    status == reqwest::StatusCode::OK
        && content_type
            .map(|ct| ct.trim().to_ascii_lowercase().starts_with("image/"))
            .unwrap_or(false)
}

pub fn cinemeta_media_kind(media_type: &str) -> &'static str {
    if media_type.trim().eq_ignore_ascii_case("movie") {
        "movie"
    } else {
        "series"
    }
}

pub fn parse_cinemeta_background(val: &serde_json::Value, poster_path: &str) -> Option<String> {
    let bg = val
        .get("meta")
        .and_then(|m| m.get("background"))
        .and_then(|b| b.as_str())?
        .trim();
    if !(bg.starts_with("http://") || bg.starts_with("https://")) {
        return None;
    }
    if has_distinct_backdrop(bg, poster_path) {
        Some(bg.to_string())
    } else {
        None
    }
}

async fn load_discover_cache_async(
    db_path: &Path,
    category: MediaCategory,
    genre: MediaGenre,
    page: u32,
) -> Option<Vec<MediaItem>> {
    let db_path_owned = db_path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        load_discover_cache_at_path(&db_path_owned, category, genre, page)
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
    genre: MediaGenre,
    page: u32,
    db_path: &Path,
) -> Result<PaginatedResults, String> {
    match live_result {
        Ok(res) if !res.items.is_empty() => {
            let db_path_owned = db_path.to_path_buf();
            let items_to_cache = res.items.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let _ = save_discover_cache_at_path(
                    &db_path_owned,
                    category,
                    genre,
                    page,
                    &items_to_cache,
                );
            })
            .await;
            Ok(res)
        }
        Ok(empty_res) => {
            if let Some(mut cached_items) =
                load_discover_cache_async(db_path, category, genre, page).await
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
                load_discover_cache_async(db_path, category, genre, page).await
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

fn matches_watching_anchor(item: &MediaItem, anchors: &[MediaItem]) -> bool {
    let item_imdb = item.imdb_id.trim().to_ascii_lowercase();
    let item_title = item.title.trim().to_ascii_lowercase();
    let item_type = item.media_type.trim().to_ascii_lowercase();

    anchors.iter().any(|anchor| {
        let a_imdb = anchor.imdb_id.trim().to_ascii_lowercase();
        if !a_imdb.is_empty() && !item_imdb.is_empty() && a_imdb == item_imdb {
            return true;
        }
        if anchor.tmdb_id > 0
            && item.tmdb_id == anchor.tmdb_id
            && item_type == anchor.media_type.trim().to_ascii_lowercase()
        {
            return true;
        }
        let a_title = anchor.title.trim().to_ascii_lowercase();
        !a_title.is_empty() && !item_title.is_empty() && a_title == item_title
    })
}

fn candidate_sort_rating(item: &MediaItem) -> f64 {
    if item.imdb_rating > 0.0 {
        item.imdb_rating
    } else {
        item.tmdb_rating
    }
}

fn candidate_dedup_key(item: &MediaItem) -> String {
    let imdb = item.imdb_id.trim().to_ascii_lowercase();
    if !imdb.is_empty() {
        format!("imdb:{imdb}")
    } else if item.tmdb_id > 0 {
        format!("tmdb:{}:{}", item.media_type.trim().to_ascii_lowercase(), item.tmdb_id)
    } else {
        format!("title:{}", item.title.trim().to_ascii_lowercase())
    }
}

/// Pure helper merging per-anchor recommendation lists for a category shelf:
/// 1. Enforces pool rules (`!is_anime` for Movies/Web Series; `is_anime` for Anime).
/// 2. Excludes every title in `all_watching_anchors`.
/// 3. Deduplicates (preferring posters and higher ratings).
/// 4. Prioritizes candidates matching 2+ distinct anchors' genres (overlap DESC, rating DESC).
/// 5. Round-robin interleaves the remaining per-anchor lists (`[A1, B1, C1, A2, B2, C2, ...]`).
pub fn merge_group_recommendations(
    per_anchor: Vec<Vec<MediaItem>>,
    anchor_genres: &[Vec<MediaGenre>],
    target_category: MediaCategory,
    all_watching_anchors: &[MediaItem],
) -> Vec<MediaItem> {
    let allowed = |item: &MediaItem| -> bool {
        match target_category {
            MediaCategory::Anime => item.is_anime,
            MediaCategory::Movies | MediaCategory::WebSeries => !item.is_anime,
            MediaCategory::All => true,
        }
    };

    // Build per-anchor unique non-All genre sets for overlap scoring
    let anchor_genre_sets: Vec<HashSet<MediaGenre>> = anchor_genres
        .iter()
        .map(|list| {
            list.iter()
                .copied()
                .filter(|&g| g != MediaGenre::All)
                .collect()
        })
        .collect();

    // Global deduplication keeping the best copy (poster > higher rating)
    let mut best_by_key: HashMap<String, MediaItem> = HashMap::new();
    let mut best_by_title: HashMap<String, String> = HashMap::new();
    let mut filtered_lists: Vec<Vec<String>> = Vec::with_capacity(per_anchor.len());

    let is_better = |cand: &MediaItem, prev: &MediaItem| -> bool {
        let cand_has_poster = !cand.poster_path.trim().is_empty();
        let prev_has_poster = !prev.poster_path.trim().is_empty();
        if cand_has_poster != prev_has_poster {
            return cand_has_poster;
        }
        candidate_sort_rating(cand) > candidate_sort_rating(prev)
    };

    for list in per_anchor {
        let mut keys_in_list = Vec::with_capacity(list.len());
        let mut seen_in_list: HashSet<String> = HashSet::new();
        for item in list {
            if !allowed(&item) || matches_watching_anchor(&item, all_watching_anchors) {
                continue;
            }
            let title_norm = item.title.trim().to_ascii_lowercase();
            let raw_key = candidate_dedup_key(&item);
            let canonical_key = if !title_norm.is_empty() {
                if let Some(existing_key) = best_by_title.get(&title_norm) {
                    existing_key.clone()
                } else {
                    best_by_title.insert(title_norm, raw_key.clone());
                    raw_key
                }
            } else {
                raw_key
            };

            if let Some(prev) = best_by_key.get(&canonical_key) {
                if is_better(&item, prev) {
                    best_by_key.insert(canonical_key.clone(), item);
                }
            } else {
                best_by_key.insert(canonical_key.clone(), item);
            }

            if seen_in_list.insert(canonical_key.clone()) {
                keys_in_list.push(canonical_key);
            }
        }
        filtered_lists.push(keys_in_list);
    }

    // Score overlap across distinct anchors
    let mut shared: Vec<(usize, f64, String)> = Vec::new();
    let mut shared_keys: HashSet<String> = HashSet::new();
    for (key, item) in &best_by_key {
        let overlap = anchor_genre_sets
            .iter()
            .filter(|gset| gset.iter().any(|&g| g.matches_item(item)))
            .count();
        if overlap >= 2 {
            shared.push((overlap, candidate_sort_rating(item), key.clone()));
            shared_keys.insert(key.clone());
        }
    }
    shared.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.total_cmp(&a.1))
            .then_with(|| a.2.cmp(&b.2))
    });

    let mut out = Vec::with_capacity(best_by_key.len());
    let mut emitted: HashSet<String> = HashSet::new();

    for (_, _, key) in shared {
        if emitted.insert(key.clone()) {
            if let Some(item) = best_by_key.remove(&key) {
                out.push(item);
            }
        }
    }

    // Round-robin interleave remaining per-anchor items (strip shared/emitted first so slots stay balanced)
    let remaining_lists: Vec<Vec<String>> = filtered_lists
        .into_iter()
        .map(|list| {
            list.into_iter()
                .filter(|key| !shared_keys.contains(key))
                .collect()
        })
        .collect();
    let max_len = remaining_lists.iter().map(Vec::len).max().unwrap_or(0);
    for idx in 0..max_len {
        for list in &remaining_lists {
            if let Some(key) = list.get(idx) {
                if emitted.insert(key.clone()) {
                    if let Some(item) = best_by_key.remove(key) {
                        out.push(item);
                    }
                }
            }
        }
    }

    out
}

pub fn deduplicate_and_exclude_anchor(items: Vec<MediaItem>, anchor: &MediaItem) -> Vec<MediaItem> {
    let anchor_imdb = anchor.imdb_id.trim().to_ascii_lowercase();
    let anchor_title = anchor.title.trim().to_ascii_lowercase();
    let anchor_type = anchor.media_type.trim().to_ascii_lowercase();

    let mut seen_imdb: HashSet<String> = HashSet::new();
    let mut seen_tmdb: HashSet<(i64, String)> = HashSet::new();
    let mut seen_titles: HashSet<String> = HashSet::new();
    let mut out = Vec::with_capacity(items.len());

    for item in items {
        let item_imdb = item.imdb_id.trim().to_ascii_lowercase();
        let item_title = item.title.trim().to_ascii_lowercase();
        let item_type = item.media_type.trim().to_ascii_lowercase();

        if !anchor_imdb.is_empty() && !item_imdb.is_empty() && item_imdb == anchor_imdb {
            continue;
        }
        if anchor.tmdb_id > 0
            && item.tmdb_id == anchor.tmdb_id
            && item_type == anchor_type
        {
            continue;
        }
        if !anchor_title.is_empty() && !item_title.is_empty() && item_title == anchor_title {
            continue;
        }

        if !item_imdb.is_empty() && !seen_imdb.insert(item_imdb) {
            continue;
        }
        if item.tmdb_id > 0 && !seen_tmdb.insert((item.tmdb_id, item_type)) {
            continue;
        }
        if !item_title.is_empty() && !seen_titles.insert(item_title) {
            continue;
        }
        out.push(item);
    }

    out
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

/// Returns `true` when `runtimes` has >= 4 positive entries and every positive value is
/// identically `3600` (60 min) or identically `1800` (30 min) — a classic TV broadcast slot.
pub fn is_uniform_broadcast_slot_runtimes(runtimes: &[Vec<i32>]) -> bool {
    let mut count = 0usize;
    let mut all_3600 = true;
    let mut all_1800 = true;
    for &sec in runtimes.iter().flatten() {
        if sec > 0 {
            count += 1;
            if sec != 3600 {
                all_3600 = false;
            }
            if sec != 1800 {
                all_1800 = false;
            }
            if !all_3600 && !all_1800 {
                return false;
            }
        }
    }
    count >= 4 && (all_3600 || all_1800)
}

/// Returns `true` when an episodic item lacks per-episode runtime data, has zero gaps,
/// or only has uniform broadcast time-slot placeholders (`3600s` / `1800s`).
pub fn has_missing_episode_runtimes(item: &MediaItem) -> bool {
    if !item.is_episodic() {
        return false;
    }
    if is_uniform_broadcast_slot_runtimes(&item.season_episode_runtimes) {
        return true;
    }
    if item.season_episode_runtimes.is_empty() {
        return true;
    }
    let expected_seasons = item.season_episode_counts.len();
    if expected_seasons > 0 && item.season_episode_runtimes.len() < expected_seasons {
        return true;
    }
    for (s_idx, ep_secs) in item.season_episode_runtimes.iter().enumerate() {
        let target_len = item
            .season_episode_counts
            .get(s_idx)
            .copied()
            .unwrap_or(ep_secs.len() as i32)
            .max(0) as usize;
        if target_len == 0 {
            continue;
        }
        if ep_secs.len() < target_len || ep_secs[..target_len].iter().any(|&sec| sec <= 0) {
            return true;
        }
    }
    false
}

/// Merges per-season episode counts and per-episode runtimes (seconds) without wiping existing positive values.
pub fn merge_episode_runtimes(
    target: &mut MediaItem,
    counts: &[i32],
    runtimes: &[Vec<i32>],
    overwrite_existing: bool,
) {
    if !counts.is_empty() {
        let should_replace_counts = target.season_episode_counts.is_empty()
            || (overwrite_existing
                && (counts.len() > target.season_episode_counts.len()
                    || counts.iter().sum::<i32>() >= target.season_episode_counts.iter().sum::<i32>()));
        if should_replace_counts {
            target.season_episode_counts = counts.to_vec();
            target.total_seasons = counts.len() as i32;
            let sum: i32 = counts.iter().copied().sum();
            if sum > 0 && (target.total_episodes <= 0 || overwrite_existing) {
                target.total_episodes = sum;
            }
        }
    }

    if !runtimes.is_empty() {
        if target.season_episode_runtimes.len() < runtimes.len() {
            target
                .season_episode_runtimes
                .resize(runtimes.len(), Vec::new());
        }
        for (s_idx, src_eps) in runtimes.iter().enumerate() {
            let dst_eps = &mut target.season_episode_runtimes[s_idx];
            if dst_eps.len() < src_eps.len() {
                dst_eps.resize(src_eps.len(), 0);
            }
            for (ep_idx, &secs) in src_eps.iter().enumerate() {
                if secs > 0 && (overwrite_existing || dst_eps[ep_idx] <= 0) {
                    dst_eps[ep_idx] = secs;
                }
            }
        }

        let mut sum: i64 = 0;
        let mut count: i64 = 0;
        for &sec in target.season_episode_runtimes.iter().flatten() {
            if sec > 0 {
                sum += sec as i64;
                count += 1;
            }
        }
        if count > 0 && (target.runtime <= 0 || overwrite_existing) {
            target.runtime = ((sum / count + 30) / 60).max(1) as i32;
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
    if !imdb.season_episode_counts.is_empty() {
        target.season_episode_counts = imdb.season_episode_counts.clone();
        target.total_seasons = imdb.season_episode_counts.len() as i32;
        if target.total_episodes <= 0 {
            let sum: i32 = imdb.season_episode_counts.iter().copied().sum();
            if sum > 0 {
                target.total_episodes = sum;
            }
        }
    }
    if !imdb.season_episode_runtimes.is_empty() {
        merge_episode_runtimes(target, &[], &imdb.season_episode_runtimes, true);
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
    target.is_anime = target.is_anime || fallback.is_anime;
    if target.tmdb_id <= 0 && fallback.tmdb_id > 0 {
        target.tmdb_id = fallback.tmdb_id;
    }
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
    if (target.genres.is_empty()
        || (target.genres.len() == 1 && fallback.genres.len() > 1))
        && !fallback.genres.is_empty()
    {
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
    if target.season_episode_counts.is_empty() && !fallback.season_episode_counts.is_empty() {
        target.season_episode_counts = fallback.season_episode_counts.clone();
        target.total_seasons = fallback.season_episode_counts.len() as i32;
        if target.total_episodes <= 0 {
            let sum: i32 = fallback.season_episode_counts.iter().copied().sum();
            if sum > 0 {
                target.total_episodes = sum;
            }
        }
    }
    if !fallback.season_episode_runtimes.is_empty() {
        merge_episode_runtimes(target, &[], &fallback.season_episode_runtimes, false);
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
    if target.season_episode_counts.is_empty() && !tmdb.season_episode_counts.is_empty() {
        target.season_episode_counts = tmdb.season_episode_counts.clone();
        target.total_seasons = tmdb.season_episode_counts.len() as i32;
        if target.total_episodes <= 0 {
            let sum: i32 = tmdb.season_episode_counts.iter().copied().sum();
            if sum > 0 {
                target.total_episodes = sum;
            }
        }
    }
    if !tmdb.season_episode_runtimes.is_empty() {
        merge_episode_runtimes(target, &[], &tmdb.season_episode_runtimes, false);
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
            season_episode_counts: Vec::new(),
            season_episode_runtimes: Vec::new(),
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
            season_episode_counts: Vec::new(),
            season_episode_runtimes: Vec::new(),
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
            MediaGenre::All,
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
            season_episode_counts: Vec::new(),
            season_episode_runtimes: Vec::new(),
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
        let saved = finalize_discover_with_cache(
            live_ok,
            MediaCategory::Movies,
            MediaGenre::All,
            1,
            &tmp_db,
        )
        .await
        .expect("live discover should succeed");
        assert_eq!(saved.items, sample);

        // Subsequent offline/timeout failure returns cached items instead of surfacing error banner
        let cached = finalize_discover_with_cache(
            Err(timeout_msg.to_string()),
            MediaCategory::Movies,
            MediaGenre::All,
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
            season_episode_counts: Vec::new(),
            season_episode_runtimes: Vec::new(),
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

    #[test]
    fn is_uniform_broadcast_slot_runtimes_detects_stale_slots_only() {
        assert!(is_uniform_broadcast_slot_runtimes(&[vec![3600; 4]]));
        assert!(is_uniform_broadcast_slot_runtimes(&[
            vec![1800, 1800],
            vec![1800, 1800],
        ]));
        assert!(!is_uniform_broadcast_slot_runtimes(&[vec![3600; 3]]));
        assert!(!is_uniform_broadcast_slot_runtimes(&[vec![2580; 6]]));
        assert!(!is_uniform_broadcast_slot_runtimes(&[vec![3600, 2580, 3600, 3600]]));

        let mut show = MediaItem {
            imdb_id: "tt1196946".to_string(),
            tmdb_id: 0,
            media_type: "tv".to_string(),
            is_anime: false,
            title: "The Mentalist".to_string(),
            original_title: String::new(),
            tagline: String::new(),
            overview: String::new(),
            release_year: "2008".to_string(),
            poster_path: String::new(),
            backdrop_path: String::new(),
            imdb_rating: 8.2,
            tmdb_rating: 0.0,
            data_source: "IMDb".to_string(),
            genres: vec!["Crime".to_string()],
            runtime: 60,
            total_seasons: 1,
            total_episodes: 4,
            season_episode_counts: vec![4],
            season_episode_runtimes: vec![vec![3600, 3600, 3600, 3600]],
            cast: Vec::new(),
            trailer_url: None,
            watch_providers: None,
            rotten_tomatoes: None,
            metacritic_score: None,
        };
        assert!(has_missing_episode_runtimes(&show));

        show.season_episode_runtimes = vec![vec![2580, 2580, 2580, 2580]];
        assert!(!has_missing_episode_runtimes(&show));
    }

    #[test]
    fn deduplicate_and_exclude_anchor_removes_anchor_by_id_or_title_and_deduplicates() {
        let anchor = MediaItem {
            imdb_id: "tt1160419".to_string(),
            tmdb_id: 438631,
            media_type: "movie".to_string(),
            is_anime: false,
            title: "Dune".to_string(),
            original_title: String::new(),
            tagline: String::new(),
            overview: String::new(),
            release_year: "2021".to_string(),
            poster_path: "https://example.com/dune.jpg".to_string(),
            backdrop_path: String::new(),
            imdb_rating: 8.0,
            tmdb_rating: 7.8,
            data_source: "IMDb".to_string(),
            genres: vec!["Science Fiction".to_string()],
            runtime: 155,
            total_seasons: 0,
            total_episodes: 0,
            season_episode_counts: Vec::new(),
            season_episode_runtimes: Vec::new(),
            cast: Vec::new(),
            trailer_url: None,
            watch_providers: None,
            rotten_tomatoes: None,
            metacritic_score: None,
        };

        let mut same_imdb = anchor.clone();
        same_imdb.tmdb_id = 0;
        same_imdb.title = "Dune: Part One".to_string();

        let mut same_tmdb = anchor.clone();
        same_tmdb.imdb_id = String::new();
        same_tmdb.title = "Dune (2021)".to_string();

        let mut same_title_case = anchor.clone();
        same_title_case.imdb_id = "tt9999999".to_string();
        same_title_case.tmdb_id = 999999;
        same_title_case.title = "  dune ".to_string();

        let mut arrival = anchor.clone();
        arrival.imdb_id = "tt2543164".to_string();
        arrival.tmdb_id = 329865;
        arrival.title = "Arrival".to_string();

        let arrival_dup = arrival.clone();

        let mut br2049 = anchor.clone();
        br2049.imdb_id = String::new();
        br2049.tmdb_id = 335984;
        br2049.title = "Blade Runner 2049".to_string();

        let mut br2049_dup_tmdb = br2049.clone();
        br2049_dup_tmdb.title = "Blade Runner 2049 Alt".to_string();

        let result = deduplicate_and_exclude_anchor(
            vec![
                same_imdb,
                same_tmdb,
                same_title_case,
                arrival,
                arrival_dup,
                br2049,
                br2049_dup_tmdb,
            ],
            &anchor,
        );
        let titles: Vec<&str> = result.iter().map(|it| it.title.as_str()).collect();
        assert_eq!(titles, vec!["Arrival", "Blade Runner 2049"]);
    }

    #[test]
    fn merge_group_recommendations_enforces_pool_excludes_watching_prioritizes_overlap_and_interleaves() {
        let make = |imdb: &str, title: &str, is_anime: bool, rating: f64, genres: &[&str]| {
            MediaItem {
                imdb_id: imdb.to_string(),
                tmdb_id: 0,
                media_type: if is_anime { "tv" } else { "movie" }.to_string(),
                is_anime,
                title: title.to_string(),
                original_title: String::new(),
                tagline: String::new(),
                overview: String::new(),
                release_year: "2024".to_string(),
                poster_path: "https://example.com/p.jpg".to_string(),
                backdrop_path: String::new(),
                imdb_rating: rating,
                tmdb_rating: 0.0,
                data_source: "IMDb".to_string(),
                genres: genres.iter().map(|s| s.to_string()).collect(),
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
            }
        };

        let watching_a = make("tt0000001", "Dune", false, 8.0, &["Sci-Fi"]);
        let watching_b = make("tt0000002", "The Mentalist", false, 8.2, &["Crime"]);
        let all_watching = vec![watching_a.clone(), watching_b.clone()];

        let list_a = vec![
            watching_a,
            make("tt0000010", "Anime Leak", true, 9.5, &["Sci-Fi", "Crime"]),
            make("tt0000011", "A1", false, 7.5, &["Sci-Fi"]),
            make("tt0000012", "Shared Hit", false, 8.7, &["Sci-Fi", "Crime"]),
            make("tt0000013", "A2", false, 7.4, &["Sci-Fi"]),
        ];
        let list_b = vec![
            watching_b,
            make("tt0000021", "B1", false, 7.9, &["Crime"]),
            make("tt0000022", "B2", false, 7.8, &["Crime"]),
        ];

        let merged_movies = merge_group_recommendations(
            vec![list_a.clone(), list_b],
            &[vec![MediaGenre::SciFi], vec![MediaGenre::Crime]],
            MediaCategory::Movies,
            &all_watching,
        );
        let titles: Vec<&str> = merged_movies.iter().map(|it| it.title.as_str()).collect();
        assert_eq!(titles, vec!["Shared Hit", "A1", "B1", "A2", "B2"]);

        // Anime shelf keeps ONLY anime items
        let merged_anime = merge_group_recommendations(
            vec![list_a],
            &[vec![MediaGenre::SciFi]],
            MediaCategory::Anime,
            &all_watching,
        );
        let anime_titles: Vec<&str> = merged_anime.iter().map(|it| it.title.as_str()).collect();
        assert_eq!(anime_titles, vec!["Anime Leak"]);
    }

    #[test]
    fn fill_missing_imdb_details_propagates_is_anime_flag() {
        let mut target = MediaItem {
            imdb_id: "tt29927100".to_string(),
            tmdb_id: 0,
            media_type: "tv".to_string(),
            is_anime: false,
            title: "My Instant Death Ability Is Overpowered".to_string(),
            original_title: String::new(),
            tagline: String::new(),
            overview: "Existing synopsis".to_string(),
            release_year: "2024".to_string(),
            poster_path: String::new(),
            backdrop_path: String::new(),
            imdb_rating: 6.5,
            tmdb_rating: 0.0,
            data_source: "IMDb".to_string(),
            genres: vec!["Animation".to_string()],
            runtime: 24,
            total_seasons: 1,
            total_episodes: 12,
            season_episode_counts: Vec::new(),
            season_episode_runtimes: Vec::new(),
            cast: Vec::new(),
            trailer_url: None,
            watch_providers: None,
            rotten_tomatoes: None,
            metacritic_score: None,
        };
        let mut fallback = target.clone();
        fallback.is_anime = true;

        fill_missing_imdb_details(&mut target, &fallback);
        assert!(target.is_anime);
    }

    #[test]
    fn merge_group_recommendations_anime_drops_non_anime_movies_and_web_series() {
        let make = |imdb: &str, title: &str, media_type: &str, is_anime: bool, rating: f64| {
            MediaItem {
                imdb_id: imdb.to_string(),
                tmdb_id: 0,
                media_type: media_type.to_string(),
                is_anime,
                title: title.to_string(),
                original_title: String::new(),
                tagline: String::new(),
                overview: String::new(),
                release_year: "2024".to_string(),
                poster_path: "https://example.com/p.jpg".to_string(),
                backdrop_path: String::new(),
                imdb_rating: rating,
                tmdb_rating: 0.0,
                data_source: "IMDb".to_string(),
                genres: vec!["Action".to_string(), "Animation".to_string()],
                runtime: 24,
                total_seasons: 0,
                total_episodes: 0,
                season_episode_counts: Vec::new(),
                season_episode_runtimes: Vec::new(),
                cast: Vec::new(),
                trailer_url: None,
                watch_providers: None,
                rotten_tomatoes: None,
                metacritic_score: None,
            }
        };

        let anchor = make(
            "tt29927100",
            "My Instant Death Ability Is Overpowered",
            "tv",
            true,
            6.5,
        );
        let candidates = vec![
            make("tt11126994", "Arcane", "tv", false, 9.0),
            make("tt0903747", "Breaking Bad", "tv", false, 9.5),
            make("tt9990001", "Ghost Soldier", "movie", false, 7.2),
            make("tt2948356", "Frieren: Beyond Journey's End", "tv", true, 8.9),
            make("tt21209876", "Solo Leveling", "tv", true, 8.3),
        ];

        let merged = merge_group_recommendations(
            vec![candidates],
            &[vec![MediaGenre::Action]],
            MediaCategory::Anime,
            &[anchor],
        );
        assert!(merged.iter().all(|it| it.is_anime));
        let titles: Vec<&str> = merged.iter().map(|it| it.title.as_str()).collect();
        assert_eq!(
            titles,
            vec!["Frieren: Beyond Journey's End", "Solo Leveling"]
        );
    }

    #[test]
    fn normalize_image_identity_url_and_has_distinct_backdrop_catch_amazon_duplicates() {
        let sx342 = "https://m.media-amazon.com/images/M/MV5BXYZ123@._V1_SX342.jpg";
        let sx1280 = "https://m.media-amazon.com/images/M/MV5BXYZ123@._V1_SX1280.jpg?foo=1";
        assert_eq!(
            normalize_image_identity_url(sx342),
            normalize_image_identity_url(sx1280)
        );
        assert!(!has_distinct_backdrop(sx1280, sx342));

        let tmdb_rel = "/poster123.jpg";
        let tmdb_full = "https://image.tmdb.org/t/p/w500/poster123.jpg";
        assert_eq!(
            normalize_image_identity_url(tmdb_rel),
            normalize_image_identity_url(tmdb_full)
        );
        assert!(!has_distinct_backdrop(tmdb_full, tmdb_rel));

        assert!(has_distinct_backdrop(
            "https://images.metahub.space/background/medium/tt0903747/img",
            sx342
        ));
        assert!(!has_distinct_backdrop("", sx342));
    }

    #[test]
    fn metahub_validation_and_cinemeta_helpers_work_cleanly() {
        assert!(validate_metahub_response_meta(
            reqwest::StatusCode::OK,
            Some("image/jpeg")
        ));
        assert!(validate_metahub_response_meta(
            reqwest::StatusCode::OK,
            Some("Image/WebP; charset=binary")
        ));
        assert!(!validate_metahub_response_meta(
            reqwest::StatusCode::OK,
            Some("text/html; charset=utf-8")
        ));
        assert!(!validate_metahub_response_meta(
            reqwest::StatusCode::NOT_FOUND,
            Some("image/jpeg")
        ));
        assert!(!validate_metahub_response_meta(reqwest::StatusCode::OK, None));

        assert_eq!(cinemeta_media_kind("movie"), "movie");
        assert_eq!(cinemeta_media_kind("tv"), "series");

        let poster = "https://m.media-amazon.com/images/M/MV5BPOSTER._V1_SX342.jpg";
        let valid_meta = serde_json::json!({
            "meta": {
                "background": "https://images.metahub.space/background/medium/tt0903747/img"
            }
        });
        assert_eq!(
            parse_cinemeta_background(&valid_meta, poster).as_deref(),
            Some("https://images.metahub.space/background/medium/tt0903747/img")
        );

        let same_as_poster = serde_json::json!({
            "meta": {
                "background": "https://m.media-amazon.com/images/M/MV5BPOSTER._V1_SX1280.jpg"
            }
        });
        assert_eq!(parse_cinemeta_background(&same_as_poster, poster), None);

        let invalid_scheme = serde_json::json!({
            "meta": { "background": "ftp://example.com/bg.jpg" }
        });
        assert_eq!(parse_cinemeta_background(&invalid_scheme, poster), None);
    }
}
