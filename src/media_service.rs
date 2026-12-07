use crate::db::lookup_imdb_ratings_at_path;
use crate::imdb::{round_one_decimal, ImdbClient};
use crate::models::{AppEvent, MediaCategory, MediaItem, PaginatedResults};
use crate::tmdb::TmdbClient;
use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc;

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
    pub async fn discover(
        &self,
        category: MediaCategory,
        page: u32,
        tmdb_api_key: &str,
        db_path: &Path,
    ) -> Result<PaginatedResults, String> {
        match self.imdb.fetch_discover(category, page, db_path).await {
            Ok(mut res) if !res.items.is_empty() => {
                hydrate_items_from_ratings_db(&mut res.items, db_path);
                Ok(res)
            }
            Ok(empty_res) => {
                if !tmdb_api_key.trim().is_empty() {
                    let mut tmdb_res = self.tmdb.discover(tmdb_api_key, category, page).await?;
                    hydrate_items_from_ratings_db(&mut tmdb_res.items, db_path);
                    Ok(tmdb_res)
                } else {
                    Ok(empty_res)
                }
            }
            Err(err) => {
                if !tmdb_api_key.trim().is_empty() {
                    let mut tmdb_res = self.tmdb.discover(tmdb_api_key, category, page).await?;
                    hydrate_items_from_ratings_db(&mut tmdb_res.items, db_path);
                    Ok(tmdb_res)
                } else {
                    Err(err)
                }
            }
        }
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

    /// Always resolve `imdb_id` first, apply `imdb_ratings` dataset + OMDb details (plot, genres, runtime,
    /// cast, Rotten Tomatoes, Metacritic), and then use TMDB solely for missing visual/streaming assets.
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

        // 1. Resolve imdb_id if missing (TMDB /external_ids first if tmdb_id > 0, then IMDb suggestion)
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

        // 2. Fetch IMDb dataset rating + OMDb full metadata (plot, runtime, genres, cast, Rotten Tomatoes)
        let mut imdb_loaded = false;
        if !current.imdb_id.trim().is_empty() {
            if let Ok(imdb_full) = self
                .imdb
                .fetch_imdb_details(&current.imdb_id, omdb_api_key, db_path)
                .await
            {
                merge_imdb_details(&mut current, &imdb_full);
                imdb_loaded = true;
            }
        }

        if imdb_loaded {
            let _ = tx.send(AppEvent::DetailsLoaded {
                req_id,
                is_final: !has_tmdb,
                result: Ok(current.clone()),
            });
            ctx.request_repaint();

            if !has_tmdb {
                return;
            }
        } else if !has_tmdb {
            let _ = tx.send(AppEvent::DetailsLoaded {
                req_id,
                is_final: true,
                result: Ok(current),
            });
            ctx.request_repaint();
            return;
        }

        // 3. Secondary TMDB enrichment (backdrops, trailers, watch providers, missing cast portraits, and metadata if OMDb not set)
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

        match tmdb_target {
            Ok(Some((tmdb_type, tmdb_id))) => {
                match self.tmdb.details(tmdb_key, &tmdb_type, tmdb_id, region).await {
                    Ok(tmdb_full) => {
                        merge_tmdb_secondary_assets(&mut current, &tmdb_full);
                        let _ = tx.send(AppEvent::DetailsLoaded {
                            req_id,
                            is_final: true,
                            result: Ok(current),
                        });
                    }
                    Err(err) => {
                        if imdb_loaded || !current.title.is_empty() {
                            let _ = tx.send(AppEvent::DetailsLoaded {
                                req_id,
                                is_final: true,
                                result: Ok(current),
                            });
                        } else {
                            let _ = tx.send(AppEvent::DetailsLoaded {
                                req_id,
                                is_final: true,
                                result: Err(err),
                            });
                        }
                    }
                }
            }
            Ok(None) => {
                let _ = tx.send(AppEvent::DetailsLoaded {
                    req_id,
                    is_final: true,
                    result: Ok(current),
                });
            }
            Err(err) => {
                if imdb_loaded || !current.title.is_empty() {
                    let _ = tx.send(AppEvent::DetailsLoaded {
                        req_id,
                        is_final: true,
                        result: Ok(current),
                    });
                } else {
                    let _ = tx.send(AppEvent::DetailsLoaded {
                        req_id,
                        is_final: true,
                        result: Err(err),
                    });
                }
            }
        }
        ctx.request_repaint();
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
    if !imdb.overview.is_empty() {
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
}
