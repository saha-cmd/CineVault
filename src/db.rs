pub use crate::models::DeletedLibraryItem;
use crate::models::{
    canonical_media_key, clamp_season_and_episode, infer_data_source, parse_genres_value,
    LibraryEntry, LibrarySort, MediaCategory, MediaGenre, MediaItem, WatchPriority, WatchStatus,
};
use chrono::{DateTime, Duration as ChronoDuration, SecondsFormat, Utc};
use flate2::read::GzDecoder;
use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;

const RATINGS_TTL_SECS: i64 = 7 * 24 * 60 * 60;
const TOMBSTONE_RETENTION_DAYS: i64 = 90;

const SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS library (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    tmdb_id INTEGER NOT NULL,
    media_type TEXT NOT NULL,
    is_anime INTEGER NOT NULL DEFAULT 0,
    title TEXT NOT NULL,
    original_title TEXT NOT NULL DEFAULT '',
    tagline TEXT NOT NULL DEFAULT '',
    overview TEXT NOT NULL DEFAULT '',
    release_year TEXT NOT NULL DEFAULT '',
    poster_path TEXT NOT NULL DEFAULT '',
    backdrop_path TEXT NOT NULL DEFAULT '',
    tmdb_rating REAL NOT NULL DEFAULT 0.0,
    imdb_id TEXT NOT NULL DEFAULT '',
    imdb_rating REAL NOT NULL DEFAULT 0.0,
    genres TEXT NOT NULL DEFAULT '[]',
    runtime INTEGER NOT NULL DEFAULT 0,
    total_seasons INTEGER NOT NULL DEFAULT 0,
    total_episodes INTEGER NOT NULL DEFAULT 0,
    season_episode_counts TEXT NOT NULL DEFAULT '[]',
    season_episode_runtimes TEXT NOT NULL DEFAULT '[]',
    status TEXT NOT NULL DEFAULT 'Watch Later',
    personal_rating INTEGER NOT NULL DEFAULT 0,
    personal_notes TEXT NOT NULL DEFAULT '',
    current_season INTEGER NOT NULL DEFAULT 1,
    current_episode INTEGER NOT NULL DEFAULT 0,
    paused_at_seconds INTEGER NOT NULL DEFAULT 0,
    watch_priority INTEGER NOT NULL DEFAULT 0,
    date_added TEXT NOT NULL,
    date_updated TEXT NOT NULL,
    UNIQUE(tmdb_id, media_type)
);
CREATE INDEX IF NOT EXISTS idx_library_date_added ON library(date_added DESC);
CREATE INDEX IF NOT EXISTS idx_library_status ON library(status);
CREATE TABLE IF NOT EXISTS imdb_ratings (
    tconst TEXT PRIMARY KEY,
    average_rating REAL NOT NULL,
    num_votes INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS imdb_sync_meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS discover_cache (
    cache_key TEXT PRIMARY KEY,
    payload_json TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS library_tombstones (
    item_key TEXT PRIMARY KEY,
    imdb_id TEXT NOT NULL DEFAULT '',
    tmdb_id INTEGER NOT NULL DEFAULT 0,
    media_type TEXT NOT NULL,
    deleted_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_tombstones_deleted_at ON library_tombstones(deleted_at);
";

const SELECT_COLUMNS: &str = "
    id, tmdb_id, media_type, is_anime, title, original_title, tagline,
    overview, release_year, poster_path, backdrop_path, tmdb_rating,
    imdb_id, imdb_rating, genres,
    runtime, total_seasons, total_episodes, status, personal_rating,
    personal_notes, current_season, current_episode, date_added, date_updated,
    paused_at_seconds, season_episode_counts, season_episode_runtimes, watch_priority
";

#[derive(Debug, Default, Clone)]
pub struct LibraryStatusIndex {
    pub by_imdb: HashMap<String, WatchStatus>,
    pub by_tmdb: HashMap<(i64, String), WatchStatus>,
    pub priority_by_imdb: HashMap<String, WatchPriority>,
    pub priority_by_tmdb: HashMap<(i64, String), WatchPriority>,
}

impl LibraryStatusIndex {
    pub fn get_for_item(&self, item: &MediaItem) -> Option<WatchStatus> {
        let imdb = item.imdb_id.trim();
        if !imdb.is_empty() {
            if let Some(st) = self.by_imdb.get(imdb) {
                return Some(*st);
            }
        }
        if item.tmdb_id > 0 {
            if let Some(st) = self.by_tmdb.get(&(item.tmdb_id, item.media_type.clone())) {
                return Some(*st);
            }
        }
        None
    }

    pub fn get_priority_for_item(&self, item: &MediaItem) -> WatchPriority {
        if self.get_for_item(item) != Some(WatchStatus::WatchLater) {
            return WatchPriority::Normal;
        }
        let imdb = item.imdb_id.trim();
        if !imdb.is_empty() {
            if let Some(p) = self.priority_by_imdb.get(imdb) {
                return *p;
            }
        }
        if item.tmdb_id > 0 {
            if let Some(p) = self
                .priority_by_tmdb
                .get(&(item.tmdb_id, item.media_type.clone()))
            {
                return *p;
            }
        }
        WatchPriority::Normal
    }

    pub fn is_completed(&self, item: &MediaItem) -> bool {
        self.get_for_item(item) == Some(WatchStatus::Completed)
    }
}

fn default_app_name() -> String {
    "CineVault".to_string()
}

fn default_envelope_version() -> u32 {
    2
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportEnvelope {
    #[serde(default = "default_app_name")]
    pub app: String,
    #[serde(default = "default_envelope_version")]
    pub version: u32,
    #[serde(default)]
    pub exported_at: String,
    #[serde(default)]
    pub count: usize,
    #[serde(default)]
    pub items: Vec<LibraryEntry>,
    #[serde(default)]
    pub deleted_items: Vec<DeletedLibraryItem>,
}

pub struct Database {
    conn: Connection,
}

impl Database {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("Failed to create database directory: {e}"))?;
            }
        }

        let conn = Connection::open(path)
            .map_err(|e| format!("Failed to open SQLite database '{}': {e}", path.display()))?;

        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(|e| format!("Failed to set SQLite WAL mode: {e}"))?;
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(|e| format!("Failed to set SQLite busy timeout: {e}"))?;

        conn.execute_batch(SCHEMA_SQL)
            .map_err(|e| format!("Failed to initialize SQLite schema: {e}"))?;
        run_migrations(&conn)?;

        Ok(Self { conn })
    }

    #[cfg(test)]
    pub fn open_in_memory() -> Result<Self, String> {
        let conn = Connection::open_in_memory()
            .map_err(|e| format!("Failed to open in-memory SQLite DB: {e}"))?;
        conn.execute_batch(SCHEMA_SQL)
            .map_err(|e| format!("Failed to initialize SQLite schema: {e}"))?;
        run_migrations(&conn)?;
        Ok(Self { conn })
    }

    #[allow(dead_code)]
    pub fn save_discover_cache(
        &self,
        cache_key: &str,
        items: &[MediaItem],
    ) -> Result<(), String> {
        save_discover_cache_on_conn(&self.conn, cache_key, items)
    }

    #[allow(dead_code)]
    pub fn load_discover_cache(&self, cache_key: &str) -> Result<Option<Vec<MediaItem>>, String> {
        load_discover_cache_on_conn(&self.conn, cache_key)
    }

    pub fn needs_imdb_ratings_sync(&self) -> Result<bool, String> {
        let has_any: bool = self
            .conn
            .query_row("SELECT EXISTS(SELECT 1 FROM imdb_ratings)", [], |row| row.get(0))
            .map_err(|e| format!("Failed checking imdb_ratings table: {e}"))?;
        if !has_any {
            return Ok(true);
        }

        let last_ts: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM imdb_sync_meta WHERE key = 'ratings_last_synced_utc'",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| format!("Failed checking imdb_sync_meta: {e}"))?;

        let Some(ts_str) = last_ts else {
            return Ok(true);
        };
        let Ok(ts) = ts_str.trim().parse::<i64>() else {
            return Ok(true);
        };

        let age = Utc::now().timestamp() - ts;
        Ok(age >= RATINGS_TTL_SECS)
    }

    pub fn get_imdb_rating(&self, tconst: &str) -> Result<Option<(f64, i64)>, String> {
        let clean = tconst.trim();
        if clean.is_empty() {
            return Ok(None);
        }
        self.conn
            .query_row(
                "SELECT average_rating, num_votes FROM imdb_ratings WHERE tconst = ?1 LIMIT 1",
                params![clean],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|e| format!("Failed querying imdb_ratings: {e}"))
    }

    pub fn get_imdb_ratings_batch(
        &self,
        ids: &[String],
    ) -> Result<HashMap<String, (f64, i64)>, String> {
        let mut map = HashMap::new();
        let mut stmt = self
            .conn
            .prepare("SELECT average_rating, num_votes FROM imdb_ratings WHERE tconst = ?1 LIMIT 1")
            .map_err(|e| format!("Failed preparing imdb_ratings batch query: {e}"))?;

        for id in ids {
            let clean = id.trim();
            if clean.is_empty() || map.contains_key(clean) {
                continue;
            }
            if let Some(pair) = stmt
                .query_row(params![clean], |row| {
                    Ok((row.get::<_, f64>(0)?, row.get::<_, i64>(1)?))
                })
                .optional()
                .map_err(|e| format!("Failed querying imdb_ratings batch: {e}"))?
            {
                map.insert(clean.to_string(), pair);
            }
        }
        Ok(map)
    }

    pub fn get_by_imdb(&self, imdb_id: &str) -> Result<Option<LibraryEntry>, String> {
        let trimmed = imdb_id.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        let sql = format!("SELECT {SELECT_COLUMNS} FROM library WHERE imdb_id = ?1 LIMIT 1");
        self.conn
            .query_row(&sql, params![trimmed], row_to_entry)
            .optional()
            .map_err(|e| format!("Failed to query library entry by IMDb ID: {e}"))
    }

    pub fn get_by_tmdb(&self, tmdb_id: i64, media_type: &str) -> Result<Option<LibraryEntry>, String> {
        if tmdb_id <= 0 {
            return Ok(None);
        }
        let sql = format!(
            "SELECT {SELECT_COLUMNS} FROM library WHERE tmdb_id = ?1 AND media_type = ?2 LIMIT 1"
        );
        self.conn
            .query_row(&sql, params![tmdb_id, media_type], row_to_entry)
            .optional()
            .map_err(|e| format!("Failed to query library entry: {e}"))
    }

    pub fn get_by_identity(
        &self,
        imdb_id: &str,
        tmdb_id: i64,
        media_type: &str,
    ) -> Result<Option<LibraryEntry>, String> {
        if let Some(entry) = self.get_by_imdb(imdb_id)? {
            return Ok(Some(entry));
        }
        self.get_by_tmdb(tmdb_id, media_type)
    }

    /// Upsert an entry from a `MediaItem` with a target status, preserving
    /// existing personal tracking (`personal_rating`, `personal_notes`, season/episode,
    /// `date_added`) and rich metadata if already stored.
    pub fn upsert_from_media_item(
        &self,
        item: &MediaItem,
        status: WatchStatus,
    ) -> Result<LibraryEntry, String> {
        let existing = self.get_by_identity(&item.imdb_id, item.tmdb_id, &item.media_type)?;
        let entry = match existing {
            Some(mut cur) => {
                merge_item_metadata_into_entry(&mut cur, item);
                cur.status = status;
                if status == WatchStatus::Completed {
                    cur.paused_at_seconds = 0;
                }
                cur
            }
            None => item.to_library_entry(status),
        };

        self.upsert_entry(&entry)
    }

    /// Backfill IMDb/TMDB metadata for an existing saved library item without altering
    /// user-managed fields (`status`, `personal_rating`, `personal_notes`, progress, `date_added`).
    pub fn backfill_metadata_if_present(&self, item: &MediaItem) -> Result<Option<LibraryEntry>, String> {
        let Some(mut cur) = self.get_by_identity(&item.imdb_id, item.tmdb_id, &item.media_type)? else {
            return Ok(None);
        };
        let before = cur.clone();
        merge_item_metadata_into_entry(&mut cur, item);
        if cur != before {
            let saved = self.upsert_entry(&cur)?;
            Ok(Some(saved))
        } else {
            Ok(Some(cur))
        }
    }

    pub fn count_watching_items(&self) -> Result<usize, String> {
        count_watching_items_on_conn(&self.conn)
    }

    /// Insert or update a full `LibraryEntry` keyed on `imdb_id` (when non-empty)
    /// or `(tmdb_id, media_type)`.
    pub fn upsert_entry(&self, entry: &LibraryEntry) -> Result<LibraryEntry, String> {
        let now = utc_now_iso();
        let trimmed_imdb = entry.imdb_id.trim().to_string();

        let by_imdb = self.get_by_imdb(&trimmed_imdb)?;
        let by_tmdb = self.get_by_tmdb(entry.tmdb_id, &entry.media_type)?;

        let (existing, duplicate_id_to_remove) = match (by_imdb, by_tmdb) {
            (Some(a), Some(b)) if a.id != b.id => (Some(a), b.id),
            (Some(a), _) => (Some(a), None),
            (None, Some(b)) => (Some(b), None),
            (None, None) => (None, None),
        };

        let merged_imdb = if !trimmed_imdb.is_empty() {
            trimmed_imdb
        } else {
            existing
                .as_ref()
                .map(|e| e.imdb_id.clone())
                .unwrap_or_default()
        };
        let merged_imdb_rating = if entry.imdb_rating > 0.0 {
            entry.imdb_rating
        } else {
            existing.as_ref().map(|e| e.imdb_rating).unwrap_or(0.0)
        };
        let merged_tmdb_id = if entry.tmdb_id > 0 {
            entry.tmdb_id
        } else {
            existing.as_ref().map(|e| e.tmdb_id).unwrap_or(0)
        };
        let merged_tmdb_rating = if entry.tmdb_rating > 0.0 {
            entry.tmdb_rating
        } else {
            existing.as_ref().map(|e| e.tmdb_rating).unwrap_or(0.0)
        };

        let date_added = existing
            .as_ref()
            .map(|e| e.date_added.clone())
            .filter(|s| !s.is_empty())
            .or_else(|| (!entry.date_added.is_empty()).then(|| entry.date_added.clone()))
            .unwrap_or_else(|| now.clone());

        let date_updated = now;
        let genres_json =
            serde_json::to_string(&entry.genres).unwrap_or_else(|_| "[]".to_string());
        let merged_season_counts = if !entry.season_episode_counts.is_empty() {
            entry.season_episode_counts.clone()
        } else {
            existing
                .as_ref()
                .map(|e| e.season_episode_counts.clone())
                .unwrap_or_default()
        };
        let season_counts_json =
            serde_json::to_string(&merged_season_counts).unwrap_or_else(|_| "[]".to_string());
        let merged_season_runtimes = if !entry.season_episode_runtimes.is_empty() {
            entry.season_episode_runtimes.clone()
        } else {
            existing
                .as_ref()
                .map(|e| e.season_episode_runtimes.clone())
                .unwrap_or_default()
        };
        let season_runtimes_json =
            serde_json::to_string(&merged_season_runtimes).unwrap_or_else(|_| "[]".to_string());
        let merged_total_seasons = if !merged_season_counts.is_empty() {
            merged_season_counts.len() as i32
        } else if entry.total_seasons > 0 {
            entry.total_seasons
        } else {
            existing.as_ref().map(|e| e.total_seasons).unwrap_or(0)
        };
        let merged_total_episodes = if entry.total_episodes > 0 {
            entry.total_episodes
        } else if !merged_season_counts.is_empty() {
            merged_season_counts.iter().copied().sum()
        } else {
            existing.as_ref().map(|e| e.total_episodes).unwrap_or(0)
        };
        let clamped_rating = entry.personal_rating.clamp(0, 10);
        let (clamped_season, clamped_episode) = if !merged_season_counts.is_empty() {
            clamp_season_and_episode(
                entry.current_season,
                entry.current_episode,
                &merged_season_counts,
                merged_total_seasons,
                merged_total_episodes,
            )
        } else {
            (
                entry.current_season.max(1),
                clamp_episode(entry.current_episode, merged_total_episodes),
            )
        };
        let already_watching = existing
            .as_ref()
            .is_some_and(|e| e.status == WatchStatus::Watching);
        let (effective_status, redirected_to_watch_later) =
            resolve_watching_cap_status(&self.conn, entry.status, already_watching)?;
        let clamped_paused = if effective_status == WatchStatus::Completed || redirected_to_watch_later
        {
            0
        } else {
            entry.paused_at_seconds.max(0)
        };
        let effective_priority = if effective_status == WatchStatus::WatchLater {
            WatchPriority::from_i32(entry.watch_priority).as_i32()
        } else {
            0
        };
        let stored_tmdb_id = db_tmdb_id(&merged_imdb, merged_tmdb_id);

        if let Some(dup_id) = duplicate_id_to_remove {
            self.conn
                .execute("DELETE FROM library WHERE id = ?1", params![dup_id])
                .map_err(|e| format!("Failed to merge duplicate library row: {e}"))?;
        }

        if let Some(ref cur) = existing {
            if let Some(row_id) = cur.id {
                self.conn
                    .execute(
                        "UPDATE library SET
                            tmdb_id = ?1,
                            media_type = ?2,
                            is_anime = ?3,
                            title = ?4,
                            original_title = ?5,
                            tagline = ?6,
                            overview = ?7,
                            release_year = ?8,
                            poster_path = ?9,
                            backdrop_path = ?10,
                            tmdb_rating = ?11,
                            imdb_id = ?12,
                            imdb_rating = ?13,
                            genres = ?14,
                            runtime = ?15,
                            total_seasons = ?16,
                            total_episodes = ?17,
                            status = ?18,
                            personal_rating = ?19,
                            personal_notes = ?20,
                            current_season = ?21,
                            current_episode = ?22,
                            date_updated = ?23,
                            paused_at_seconds = ?24,
                            season_episode_counts = ?25,
                            season_episode_runtimes = ?26,
                            watch_priority = ?27
                        WHERE id = ?28",
                        params![
                            stored_tmdb_id,
                            entry.media_type,
                            if entry.is_anime { 1i64 } else { 0i64 },
                            entry.title,
                            entry.original_title,
                            entry.tagline,
                            entry.overview,
                            entry.release_year,
                            entry.poster_path,
                            entry.backdrop_path,
                            merged_tmdb_rating,
                            merged_imdb,
                            merged_imdb_rating,
                            genres_json,
                            entry.runtime,
                            merged_total_seasons,
                            merged_total_episodes,
                            effective_status.as_str(),
                            clamped_rating,
                            entry.personal_notes,
                            clamped_season,
                            clamped_episode,
                            date_updated,
                            clamped_paused,
                            season_counts_json,
                            season_runtimes_json,
                            effective_priority,
                            row_id,
                        ],
                    )
                    .map_err(|e| format!("Failed to update library entry: {e}"))?;

                clear_matching_tombstones_on_conn(
                    &self.conn,
                    &merged_imdb,
                    merged_tmdb_id,
                    &entry.media_type,
                )?;

                return self
                    .get_by_id(row_id)?
                    .ok_or_else(|| "Updated entry could not be read back from database".to_string());
            }
        }

        self.conn
            .execute(
                "INSERT INTO library (
                    tmdb_id, media_type, is_anime, title, original_title, tagline,
                    overview, release_year, poster_path, backdrop_path, tmdb_rating,
                    imdb_id, imdb_rating, genres, runtime, total_seasons, total_episodes,
                    status, personal_rating, personal_notes, current_season,
                    current_episode, date_added, date_updated, paused_at_seconds,
                    season_episode_counts, season_episode_runtimes, watch_priority
                ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6,
                    ?7, ?8, ?9, ?10, ?11,
                    ?12, ?13, ?14, ?15, ?16, ?17,
                    ?18, ?19, ?20, ?21,
                    ?22, ?23, ?24, ?25,
                    ?26, ?27, ?28
                )",
                params![
                    stored_tmdb_id,
                    entry.media_type,
                    if entry.is_anime { 1i64 } else { 0i64 },
                    entry.title,
                    entry.original_title,
                    entry.tagline,
                    entry.overview,
                    entry.release_year,
                    entry.poster_path,
                    entry.backdrop_path,
                    merged_tmdb_rating,
                    merged_imdb,
                    merged_imdb_rating,
                    genres_json,
                    entry.runtime,
                    merged_total_seasons,
                    merged_total_episodes,
                    effective_status.as_str(),
                    clamped_rating,
                    entry.personal_notes,
                    clamped_season,
                    clamped_episode,
                    date_added,
                    date_updated,
                    clamped_paused,
                    season_counts_json,
                    season_runtimes_json,
                    effective_priority,
                ],
            )
            .map_err(|e| format!("Failed to save library entry: {e}"))?;

        clear_matching_tombstones_on_conn(
            &self.conn,
            &merged_imdb,
            merged_tmdb_id,
            &entry.media_type,
        )?;

        self.get_by_identity(&merged_imdb, merged_tmdb_id, &entry.media_type)?
            .ok_or_else(|| "Saved entry could not be read back from database".to_string())
    }

    fn get_by_id(&self, row_id: i64) -> Result<Option<LibraryEntry>, String> {
        let sql = format!("SELECT {SELECT_COLUMNS} FROM library WHERE id = ?1 LIMIT 1");
        self.conn
            .query_row(&sql, params![row_id], row_to_entry)
            .optional()
            .map_err(|e| format!("Failed to query library entry by id: {e}"))
    }

    #[allow(dead_code)]
    pub fn update_status(
        &self,
        tmdb_id: i64,
        media_type: &str,
        status: WatchStatus,
    ) -> Result<bool, String> {
        self.update_status_by_identity("", tmdb_id, media_type, status)
            .map(|opt| opt.is_some())
    }

    pub fn update_status_by_identity(
        &self,
        imdb_id: &str,
        tmdb_id: i64,
        media_type: &str,
        status: WatchStatus,
    ) -> Result<Option<LibraryEntry>, String> {
        let Some(existing) = self.get_by_identity(imdb_id, tmdb_id, media_type)? else {
            return Ok(None);
        };
        let Some(row_id) = existing.id else {
            return Ok(None);
        };
        let already_watching = existing.status == WatchStatus::Watching;
        let (effective_status, redirected) =
            resolve_watching_cap_status(&self.conn, status, already_watching)?;
        let reset_paused = effective_status == WatchStatus::Completed || redirected;
        let now = utc_now_iso();
        self.conn
            .execute(
                "UPDATE library SET
                    status = ?1,
                    paused_at_seconds = CASE WHEN ?4 != 0 THEN 0 ELSE paused_at_seconds END,
                    watch_priority = CASE WHEN ?1 = 'Watch Later' THEN watch_priority ELSE 0 END,
                    date_updated = ?2
                 WHERE id = ?3",
                params![
                    effective_status.as_str(),
                    now,
                    row_id,
                    if reset_paused { 1i64 } else { 0i64 }
                ],
            )
            .map_err(|e| format!("Failed to update status: {e}"))?;
        self.get_by_id(row_id)
    }

    pub fn update_watch_priority_by_identity(
        &self,
        imdb_id: &str,
        tmdb_id: i64,
        media_type: &str,
        priority: WatchPriority,
    ) -> Result<Option<LibraryEntry>, String> {
        let Some(existing) = self.get_by_identity(imdb_id, tmdb_id, media_type)? else {
            return Ok(None);
        };
        let Some(row_id) = existing.id else {
            return Ok(None);
        };
        if existing.status != WatchStatus::WatchLater {
            return Ok(Some(existing));
        }
        let now = utc_now_iso();
        self.conn
            .execute(
                "UPDATE library SET watch_priority = ?1, date_updated = ?2 WHERE id = ?3",
                params![priority.as_i32(), now, row_id],
            )
            .map_err(|e| format!("Failed to update watch priority: {e}"))?;
        self.get_by_id(row_id)
    }

    pub fn set_entry_is_anime(
        &self,
        imdb_id: &str,
        tmdb_id: i64,
        media_type: &str,
        is_anime: bool,
    ) -> Result<Option<LibraryEntry>, String> {
        let Some(existing) = self.get_by_identity(imdb_id, tmdb_id, media_type)? else {
            return Ok(None);
        };
        let Some(row_id) = existing.id else {
            return Ok(None);
        };
        let now = utc_now_iso();
        self.conn
            .execute(
                "UPDATE library SET is_anime = ?1, date_updated = ?2 WHERE id = ?3",
                params![if is_anime { 1 } else { 0 }, now, row_id],
            )
            .map_err(|e| format!("Failed to update is_anime flag: {e}"))?;
        self.get_by_id(row_id)
    }

    #[allow(dead_code)]
    pub fn increment_episode(
        &self,
        tmdb_id: i64,
        media_type: &str,
    ) -> Result<Option<LibraryEntry>, String> {
        self.increment_episode_by_identity("", tmdb_id, media_type)
    }

    pub fn increment_episode_by_identity(
        &self,
        imdb_id: &str,
        tmdb_id: i64,
        media_type: &str,
    ) -> Result<Option<LibraryEntry>, String> {
        let Some(entry) = self.get_by_identity(imdb_id, tmdb_id, media_type)? else {
            return Ok(None);
        };
        let Some(row_id) = entry.id else {
            return Ok(None);
        };
        let (new_season, new_ep) = clamp_season_and_episode(
            entry.current_season,
            entry.current_episode.saturating_add(1),
            &entry.season_episode_counts,
            entry.total_seasons,
            entry.total_episodes,
        );
        let eff_seasons = entry.effective_total_seasons();
        let season_max_ep = entry.max_episodes_for_season(new_season);
        let should_complete = eff_seasons > 0
            && new_season >= eff_seasons
            && season_max_ep > 0
            && new_ep >= season_max_ep;
        let next_status = if should_complete {
            WatchStatus::Completed
        } else {
            entry.status
        };
        let now = utc_now_iso();
        self.conn
            .execute(
                "UPDATE library SET
                    current_season = ?1,
                    current_episode = ?2,
                    status = ?3,
                    paused_at_seconds = CASE WHEN ?2 > current_episode OR ?3 = 'Completed' THEN 0 ELSE paused_at_seconds END,
                    date_updated = ?4
                 WHERE id = ?5",
                params![new_season, new_ep, next_status.as_str(), now, row_id],
            )
            .map_err(|e| format!("Failed to increment episode: {e}"))?;
        self.get_by_id(row_id)
    }

    #[allow(dead_code)]
    pub fn remove_entry(&self, tmdb_id: i64, media_type: &str) -> Result<bool, String> {
        self.delete_entry("", tmdb_id, media_type)
    }

    pub fn remove_entry_by_identity(
        &self,
        imdb_id: &str,
        tmdb_id: i64,
        media_type: &str,
    ) -> Result<bool, String> {
        self.delete_entry(imdb_id, tmdb_id, media_type)
    }

    /// Delete a library entry and record a sync tombstone (pruning tombstones older than 90 days).
    pub fn delete_entry(
        &self,
        imdb_id: &str,
        tmdb_id: i64,
        media_type: &str,
    ) -> Result<bool, String> {
        let Some(existing) = self.get_by_identity(imdb_id, tmdb_id, media_type)? else {
            return Ok(false);
        };
        let Some(row_id) = existing.id else {
            return Ok(false);
        };
        let affected = self
            .conn
            .execute("DELETE FROM library WHERE id = ?1", params![row_id])
            .map_err(|e| format!("Failed to remove entry: {e}"))?;
        if affected > 0 {
            prune_old_tombstones_on_conn(&self.conn)?;
            let tombstone = DeletedLibraryItem {
                imdb_id: existing.imdb_id,
                tmdb_id: existing.tmdb_id,
                media_type: existing.media_type,
                deleted_at: utc_now_iso(),
            };
            upsert_tombstone_on_conn(&self.conn, &tombstone)?;
        }
        Ok(affected > 0)
    }

    pub fn list_entries(
        &self,
        status_filter: Option<WatchStatus>,
        search_query: &str,
        sort: LibrarySort,
    ) -> Result<Vec<LibraryEntry>, String> {
        let order_by = match sort {
            LibrarySort::DateAdded => "date_added DESC, id DESC",
            LibrarySort::Priority => {
                "CASE watch_priority WHEN 1 THEN 0 WHEN 2 THEN 1 WHEN 3 THEN 2 ELSE 3 END ASC, date_updated DESC, id DESC"
            }
            LibrarySort::ImdbRating => {
                "CASE WHEN imdb_rating > 0.0 THEN imdb_rating ELSE tmdb_rating END DESC, tmdb_rating DESC, title COLLATE NOCASE ASC"
            }
            LibrarySort::PersonalRating => {
                "personal_rating DESC, CASE WHEN imdb_rating > 0.0 THEN imdb_rating ELSE tmdb_rating END DESC, title COLLATE NOCASE ASC"
            }
            LibrarySort::Title => "title COLLATE NOCASE ASC",
        };

        let mut entries = match status_filter {
            Some(status) => {
                let sql = format!(
                    "SELECT {SELECT_COLUMNS} FROM library WHERE status = ?1 ORDER BY {order_by}"
                );
                let mut stmt = self
                    .conn
                    .prepare(&sql)
                    .map_err(|e| format!("Failed to prepare library query: {e}"))?;
                let rows = stmt
                    .query_map(params![status.as_str()], row_to_entry)
                    .map_err(|e| format!("Failed to query library: {e}"))?;
                collect_rows(rows)?
            }
            None => {
                let sql = format!("SELECT {SELECT_COLUMNS} FROM library ORDER BY {order_by}");
                let mut stmt = self
                    .conn
                    .prepare(&sql)
                    .map_err(|e| format!("Failed to prepare library query: {e}"))?;
                let rows = stmt
                    .query_map([], row_to_entry)
                    .map_err(|e| format!("Failed to query library: {e}"))?;
                collect_rows(rows)?
            }
        };

        let q = search_query.trim().to_lowercase();
        if !q.is_empty() {
            entries.retain(|e| {
                e.title.to_lowercase().contains(&q)
                    || e.original_title.to_lowercase().contains(&q)
                    || e.personal_notes.to_lowercase().contains(&q)
                    || e.genres.iter().any(|g| g.to_lowercase().contains(&q))
            });
        }

        Ok(entries)
    }

    pub fn status_index(&self) -> Result<LibraryStatusIndex, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT imdb_id, tmdb_id, media_type, status, watch_priority FROM library")
            .map_err(|e| format!("Failed to query status index: {e}"))?;
        let rows = stmt
            .query_map([], |row| {
                let imdb_id: String = row.get(0)?;
                let tmdb_id: i64 = row.get(1)?;
                let media_type: String = row.get(2)?;
                let status_str: String = row.get(3)?;
                let watch_priority: i32 = row.get(4)?;
                Ok((
                    imdb_id,
                    tmdb_id,
                    media_type,
                    WatchStatus::from_str_lossy(&status_str),
                    WatchPriority::from_i32(watch_priority),
                ))
            })
            .map_err(|e| format!("Failed to map status rows: {e}"))?;

        let mut index = LibraryStatusIndex::default();
        for item in rows {
            let (imdb_id, tmdb_id, media_type, status, priority) =
                item.map_err(|e| format!("Failed reading status row: {e}"))?;
            let imdb_trimmed = imdb_id.trim();
            if !imdb_trimmed.is_empty() {
                index.by_imdb.insert(imdb_trimmed.to_string(), status);
                if status == WatchStatus::WatchLater {
                    index
                        .priority_by_imdb
                        .insert(imdb_trimmed.to_string(), priority);
                }
            }
            if tmdb_id > 0 {
                index.by_tmdb.insert((tmdb_id, media_type.clone()), status);
                if status == WatchStatus::WatchLater {
                    index.priority_by_tmdb.insert((tmdb_id, media_type), priority);
                }
            }
        }
        Ok(index)
    }

    pub fn counts_by_status(&self) -> Result<(usize, HashMap<WatchStatus, usize>), String> {
        let mut counts = HashMap::new();
        for status in WatchStatus::ALL {
            counts.insert(status, 0);
        }
        let mut total = 0usize;

        let mut stmt = self
            .conn
            .prepare("SELECT status, COUNT(*) FROM library GROUP BY status")
            .map_err(|e| format!("Failed to count statuses: {e}"))?;
        let rows = stmt
            .query_map([], |row| {
                let status_str: String = row.get(0)?;
                let cnt: i64 = row.get(1)?;
                Ok((WatchStatus::from_str_lossy(&status_str), cnt.max(0) as usize))
            })
            .map_err(|e| format!("Failed to iterate status counts: {e}"))?;

        for row in rows {
            let (status, cnt) = row.map_err(|e| format!("Failed reading count row: {e}"))?;
            total += cnt;
            *counts.entry(status).or_insert(0) += cnt;
        }

        Ok((total, counts))
    }

    pub fn export_v2_json_string(&self) -> Result<(usize, String), String> {
        let items = self.list_entries(None, "", LibrarySort::DateAdded)?;
        let count = items.len();
        let deleted_items = load_active_tombstones_on_conn(&self.conn)?;
        let payload = ExportEnvelope {
            app: "CineVault".to_string(),
            version: 2,
            exported_at: utc_now_iso(),
            count,
            items,
            deleted_items,
        };
        let json = serde_json::to_string_pretty(&payload)
            .map_err(|e| format!("Failed to serialize library export: {e}"))?;
        Ok((count, json))
    }

    pub fn export_json(&self, path: &Path) -> Result<usize, String> {
        let (count, json) = self.export_v2_json_string()?;
        fs::write(path, json).map_err(|e| format!("Failed to write export file: {e}"))?;
        Ok(count)
    }

    /// Merge a remote `ExportEnvelope` JSON (v1, v2, raw array, or empty/new Drive file)
    /// into local `cinevault.db`, honoring tombstones and newer `date_updated` timestamps.
    /// Returns `(pulled_updates, applied_deletes, merged_v2_pretty_json)`.
    pub fn merge_remote_sync(&mut self, remote_json: &str) -> Result<(usize, usize, String), String> {
        let (remote_items, remote_deleted) = parse_remote_sync_payload(remote_json)?;

        let tx = self
            .conn
            .transaction()
            .map_err(|e| format!("Failed to start sync merge transaction: {e}"))?;

        let mut applied_deletes = 0usize;
        let mut pulled_updates = 0usize;

        // 1. Apply remote deleted_items if deleted_at is newer than local date_updated.
        for del in remote_deleted {
            let trimmed_imdb = del.imdb_id.trim().to_string();
            let media_type = match del.media_type.trim().to_ascii_lowercase().as_str() {
                "tv" => "tv".to_string(),
                "movie" => "movie".to_string(),
                _ => continue,
            };
            if trimmed_imdb.is_empty() && del.tmdb_id <= 0 {
                continue;
            }
            let normalized_del = DeletedLibraryItem {
                imdb_id: trimmed_imdb,
                tmdb_id: del.tmdb_id.max(0),
                media_type,
                deleted_at: del.deleted_at,
            };

            if let Some(local) = find_entry_in_tx(
                &tx,
                &normalized_del.imdb_id,
                normalized_del.tmdb_id,
                &normalized_del.media_type,
            )? {
                if compare_iso_timestamps(&normalized_del.deleted_at, &local.date_updated)
                    == Ordering::Greater
                {
                    if let Some(row_id) = local.id {
                        tx.execute("DELETE FROM library WHERE id = ?1", params![row_id])
                            .map_err(|e| format!("Failed deleting entry during sync: {e}"))?;
                        applied_deletes += 1;
                    }
                    upsert_tombstone_on_conn(&tx, &normalized_del)?;
                }
            } else {
                upsert_tombstone_on_conn(&tx, &normalized_del)?;
            }
        }

        // 2. Merge remote items against local entries + local tombstones.
        let mut local_tombstones = load_all_tombstones_on_conn(&tx)?;
        let now = utc_now_iso();

        for mut remote_entry in remote_items {
            remote_entry.imdb_id = remote_entry.imdb_id.trim().to_string();
            if (remote_entry.imdb_id.is_empty() && remote_entry.tmdb_id <= 0)
                || remote_entry.title.trim().is_empty()
            {
                continue;
            }
            let Some(media_type) = normalize_media_type(&remote_entry.media_type) else {
                continue;
            };
            remote_entry.media_type = media_type;

            if remote_entry.date_added.trim().is_empty() {
                remote_entry.date_added = if !remote_entry.date_updated.trim().is_empty() {
                    remote_entry.date_updated.clone()
                } else {
                    now.clone()
                };
            }
            if remote_entry.date_updated.trim().is_empty() {
                remote_entry.date_updated = now.clone();
            }

            let by_imdb = if !remote_entry.imdb_id.is_empty() {
                find_entry_by_imdb_in_tx(&tx, &remote_entry.imdb_id)?
            } else {
                None
            };
            let by_tmdb = if remote_entry.tmdb_id > 0 {
                find_entry_by_tmdb_in_tx(&tx, remote_entry.tmdb_id, &remote_entry.media_type)?
            } else {
                None
            };

            let (existing, dup_id) = match (by_imdb, by_tmdb) {
                (Some(a), Some(b)) if a.id != b.id => (Some(a), b.id),
                (Some(a), _) => (Some(a), None),
                (None, Some(b)) => (Some(b), None),
                (None, None) => (None, None),
            };

            match existing {
                None => {
                    let blocked_by_tombstone = local_tombstones.iter().any(|t| {
                        tombstone_matches_identity(
                            t,
                            &remote_entry.imdb_id,
                            remote_entry.tmdb_id,
                            &remote_entry.media_type,
                        ) && compare_iso_timestamps(&t.deleted_at, &remote_entry.date_updated)
                            != Ordering::Less
                    });
                    if blocked_by_tombstone {
                        continue;
                    }

                    let (effective_status, redirected) =
                        resolve_watching_cap_status(&tx, remote_entry.status, false)?;
                    if redirected {
                        remote_entry.status = effective_status;
                        remote_entry.paused_at_seconds = 0;
                    }
                    insert_entry_preserving_timestamps_in_tx(&tx, &remote_entry)?;
                    clear_matching_tombstones_on_conn(
                        &tx,
                        &remote_entry.imdb_id,
                        remote_entry.tmdb_id,
                        &remote_entry.media_type,
                    )?;
                    local_tombstones.retain(|t| {
                        !tombstone_matches_identity(
                            t,
                            &remote_entry.imdb_id,
                            remote_entry.tmdb_id,
                            &remote_entry.media_type,
                        )
                    });
                    pulled_updates += 1;
                }
                Some(local) => {
                    if should_remote_entry_win(&local, &remote_entry) {
                        let mut merged = merge_remote_winner(&local, &remote_entry);
                        let already_watching = local.status == WatchStatus::Watching;
                        let (effective_status, redirected) =
                            resolve_watching_cap_status(&tx, merged.status, already_watching)?;
                        if redirected {
                            merged.status = effective_status;
                            merged.paused_at_seconds = 0;
                        }
                        if let Some(d_id) = dup_id {
                            tx.execute("DELETE FROM library WHERE id = ?1", params![d_id])
                                .map_err(|e| format!("Failed merging duplicate sync row: {e}"))?;
                        }
                        if let Some(row_id) = local.id {
                            update_entry_preserving_timestamps_in_tx(&tx, row_id, &merged)?;
                        }
                        clear_matching_tombstones_on_conn(
                            &tx,
                            &merged.imdb_id,
                            merged.tmdb_id,
                            &merged.media_type,
                        )?;
                        pulled_updates += 1;
                    }
                }
            }
        }

        prune_old_tombstones_on_conn(&tx)?;
        tx.commit()
            .map_err(|e| format!("Failed to commit sync merge transaction: {e}"))?;

        let (_, merged_json) = self.export_v2_json_string()?;
        Ok((pulled_updates, applied_deletes, merged_json))
    }

    pub fn import_json(&mut self, path: &Path) -> Result<(usize, usize), String> {
        let content =
            fs::read_to_string(path).map_err(|e| format!("Failed to read import file: {e}"))?;
        self.import_json_str(&content)
    }

    pub fn import_json_str(&mut self, content: &str) -> Result<(usize, usize), String> {
        let value: serde_json::Value = serde_json::from_str(content)
            .map_err(|e| format!("Invalid JSON in import file: {e}"))?;

        let raw_items = if let Some(arr) = value.as_array() {
            arr.clone()
        } else if let Some(arr) = value.get("items").and_then(|v| v.as_array()) {
            arr.clone()
        } else {
            return Err(
                "Import JSON must be a CineVault export object with 'items' or a JSON array"
                    .to_string(),
            );
        };

        let tx = self
            .conn
            .transaction()
            .map_err(|e| format!("Failed to start SQLite import transaction: {e}"))?;

        let now = utc_now_iso();
        let mut imported = 0usize;
        let mut skipped = 0usize;

        for raw_item in raw_items {
            let Ok(mut entry) = serde_json::from_value::<LibraryEntry>(raw_item) else {
                skipped += 1;
                continue;
            };

            let trimmed_imdb = entry.imdb_id.trim().to_string();
            if (trimmed_imdb.is_empty() && entry.tmdb_id <= 0) || entry.title.trim().is_empty() {
                skipped += 1;
                continue;
            }
            entry.imdb_id = trimmed_imdb;

            let media_type = match entry.media_type.trim().to_ascii_lowercase().as_str() {
                "tv" => "tv".to_string(),
                "movie" => "movie".to_string(),
                _ => {
                    skipped += 1;
                    continue;
                }
            };
            entry.media_type = media_type;

            let date_added = if entry.date_added.trim().is_empty() {
                now.clone()
            } else {
                entry.date_added.clone()
            };
            let date_updated = if entry.date_updated.trim().is_empty() {
                now.clone()
            } else {
                entry.date_updated.clone()
            };

            let genres_json =
                serde_json::to_string(&entry.genres).unwrap_or_else(|_| "[]".to_string());
            let season_counts_json = serde_json::to_string(&entry.season_episode_counts)
                .unwrap_or_else(|_| "[]".to_string());
            let season_runtimes_json = serde_json::to_string(&entry.season_episode_runtimes)
                .unwrap_or_else(|_| "[]".to_string());
            let clamped_rating = entry.personal_rating.clamp(0, 10);
            let (clamped_season, clamped_episode) = if !entry.season_episode_counts.is_empty() {
                clamp_season_and_episode(
                    entry.current_season,
                    entry.current_episode,
                    &entry.season_episode_counts,
                    entry.total_seasons,
                    entry.total_episodes,
                )
            } else {
                (
                    entry.current_season.max(1),
                    clamp_episode(entry.current_episode, entry.total_episodes),
                )
            };
            let clamped_paused = if entry.status == WatchStatus::Completed {
                0
            } else {
                entry.paused_at_seconds.max(0)
            };

            let existing_id: Option<i64> = if !entry.imdb_id.is_empty() {
                tx.query_row(
                    "SELECT id FROM library WHERE imdb_id = ?1 LIMIT 1",
                    params![entry.imdb_id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| format!("Failed checking existing IMDb row during import: {e}"))?
            } else {
                None
            }
            .or_else(|| {
                if entry.tmdb_id > 0 {
                    tx.query_row(
                        "SELECT id FROM library WHERE tmdb_id = ?1 AND media_type = ?2 LIMIT 1",
                        params![entry.tmdb_id, entry.media_type],
                        |r| r.get(0),
                    )
                    .optional()
                    .ok()
                    .flatten()
                } else {
                    None
                }
            });

            let already_watching = if let Some(row_id) = existing_id {
                let existing_status: Option<String> = tx
                    .query_row(
                        "SELECT status FROM library WHERE id = ?1",
                        params![row_id],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(|e| format!("Failed checking existing status during import: {e}"))?;
                existing_status
                    .as_deref()
                    .is_some_and(|s| WatchStatus::from_str_lossy(s) == WatchStatus::Watching)
            } else {
                false
            };
            let (effective_status, redirected) =
                resolve_watching_cap_status(&tx, entry.status, already_watching)?;
            entry.status = effective_status;
            let clamped_paused = if entry.status == WatchStatus::Completed || redirected {
                0
            } else {
                clamped_paused
            };

            let effective_priority = if entry.status == WatchStatus::WatchLater {
                WatchPriority::from_i32(entry.watch_priority).as_i32()
            } else {
                0
            };

            let stored_tmdb_id = db_tmdb_id(&entry.imdb_id, entry.tmdb_id);

            if let Some(row_id) = existing_id {
                tx.execute(
                    "UPDATE library SET
                        tmdb_id = CASE WHEN ?1 > 0 THEN ?1 ELSE tmdb_id END,
                        media_type = ?2,
                        is_anime = ?3,
                        title = ?4,
                        original_title = ?5,
                        tagline = ?6,
                        overview = ?7,
                        release_year = ?8,
                        poster_path = ?9,
                        backdrop_path = ?10,
                        tmdb_rating = CASE WHEN ?11 > 0.0 THEN ?11 ELSE tmdb_rating END,
                        imdb_id = CASE WHEN ?12 != '' THEN ?12 ELSE imdb_id END,
                        imdb_rating = CASE WHEN ?13 > 0.0 THEN ?13 ELSE imdb_rating END,
                        genres = ?14,
                        runtime = ?15,
                        total_seasons = ?16,
                        total_episodes = ?17,
                        status = ?18,
                        personal_rating = ?19,
                        personal_notes = ?20,
                        current_season = ?21,
                        current_episode = ?22,
                        date_updated = ?23,
                        paused_at_seconds = ?24,
                        season_episode_counts = CASE WHEN ?25 != '[]' THEN ?25 ELSE season_episode_counts END,
                        season_episode_runtimes = CASE WHEN ?26 != '[]' THEN ?26 ELSE season_episode_runtimes END,
                        watch_priority = ?27
                    WHERE id = ?28",
                    params![
                        stored_tmdb_id,
                        entry.media_type,
                        if entry.is_anime { 1i64 } else { 0i64 },
                        entry.title,
                        entry.original_title,
                        entry.tagline,
                        entry.overview,
                        entry.release_year,
                        entry.poster_path,
                        entry.backdrop_path,
                        entry.tmdb_rating,
                        entry.imdb_id,
                        entry.imdb_rating,
                        genres_json,
                        entry.runtime,
                        entry.total_seasons,
                        entry.total_episodes,
                        entry.status.as_str(),
                        clamped_rating,
                        entry.personal_notes,
                        clamped_season,
                        clamped_episode,
                        date_updated,
                        clamped_paused,
                        season_counts_json,
                        season_runtimes_json,
                        effective_priority,
                        row_id,
                    ],
                )
                .map_err(|e| format!("Failed updating imported entry '{}': {e}", entry.title))?;
            } else {
                tx.execute(
                    "INSERT INTO library (
                        tmdb_id, media_type, is_anime, title, original_title, tagline,
                        overview, release_year, poster_path, backdrop_path, tmdb_rating,
                        imdb_id, imdb_rating, genres, runtime, total_seasons, total_episodes,
                        status, personal_rating, personal_notes, current_season,
                        current_episode, date_added, date_updated, paused_at_seconds,
                        season_episode_counts, season_episode_runtimes, watch_priority
                    ) VALUES (
                        ?1, ?2, ?3, ?4, ?5, ?6,
                        ?7, ?8, ?9, ?10, ?11,
                        ?12, ?13, ?14, ?15, ?16, ?17,
                        ?18, ?19, ?20, ?21,
                        ?22, ?23, ?24, ?25,
                        ?26, ?27, ?28
                    )",
                    params![
                        stored_tmdb_id,
                        entry.media_type,
                        if entry.is_anime { 1i64 } else { 0i64 },
                        entry.title,
                        entry.original_title,
                        entry.tagline,
                        entry.overview,
                        entry.release_year,
                        entry.poster_path,
                        entry.backdrop_path,
                        entry.tmdb_rating,
                        entry.imdb_id,
                        entry.imdb_rating,
                        genres_json,
                        entry.runtime,
                        entry.total_seasons,
                        entry.total_episodes,
                        entry.status.as_str(),
                        clamped_rating,
                        entry.personal_notes,
                        clamped_season,
                        clamped_episode,
                        date_added,
                        date_updated,
                        clamped_paused,
                        season_counts_json,
                        season_runtimes_json,
                        effective_priority,
                    ],
                )
                .map_err(|e| format!("Failed importing entry '{}': {e}", entry.title))?;
            }

            imported += 1;
            clear_matching_tombstones_on_conn(
                &tx,
                &entry.imdb_id,
                entry.tmdb_id,
                &entry.media_type,
            )?;
        }

        tx.commit()
            .map_err(|e| format!("Failed to commit SQLite import transaction: {e}"))?;

        Ok((imported, skipped))
    }
}

pub fn clamp_episode(episode: i32, total_episodes: i32) -> i32 {
    let non_neg = episode.max(0);
    if total_episodes > 0 {
        non_neg.min(total_episodes)
    } else {
        non_neg
    }
}

/// Bulk-import `title.ratings.tsv.gz` into `imdb_ratings` inside a single SQLite transaction.
pub fn sync_imdb_ratings_from_gzip_reader<R: Read>(
    db_path: &Path,
    gzip_reader: R,
) -> Result<usize, String> {
    if let Some(parent) = db_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create database directory: {e}"))?;
        }
    }
    let mut conn = Connection::open(db_path)
        .map_err(|e| format!("Failed to open SQLite database for ratings sync: {e}"))?;
    conn.pragma_update(None, "journal_mode", "WAL")
        .map_err(|e| format!("Failed setting WAL mode for ratings sync: {e}"))?;
    conn.pragma_update(None, "synchronous", "NORMAL")
        .map_err(|e| format!("Failed setting synchronous mode: {e}"))?;
    conn.busy_timeout(std::time::Duration::from_secs(15))
        .map_err(|e| format!("Failed setting busy_timeout: {e}"))?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS imdb_ratings (
            tconst TEXT PRIMARY KEY,
            average_rating REAL NOT NULL,
            num_votes INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS imdb_sync_meta (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );",
    )
    .map_err(|e| format!("Failed preparing imdb_ratings table: {e}"))?;

    sync_imdb_ratings_on_conn(&mut conn, gzip_reader)
}

pub fn sync_imdb_ratings_on_conn<R: Read>(
    conn: &mut Connection,
    gzip_reader: R,
) -> Result<usize, String> {
    let decoder = GzDecoder::new(gzip_reader);
    let mut buf_reader = BufReader::with_capacity(64 * 1024, decoder);
    let tx = conn
        .transaction()
        .map_err(|e| format!("Failed starting imdb_ratings transaction: {e}"))?;

    let mut count = 0usize;
    {
        let mut stmt = tx
            .prepare(
                "INSERT INTO imdb_ratings (tconst, average_rating, num_votes)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(tconst) DO UPDATE SET
                    average_rating = excluded.average_rating,
                    num_votes = excluded.num_votes",
            )
            .map_err(|e| format!("Failed preparing imdb_ratings insert: {e}"))?;

        let mut line = String::new();
        loop {
            line.clear();
            let read_bytes = buf_reader
                .read_line(&mut line)
                .map_err(|e| format!("Failed reading gzipped TSV line: {e}"))?;
            if read_bytes == 0 {
                break;
            }
            let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
            if trimmed.is_empty() || trimmed.starts_with("tconst\t") {
                continue;
            }
            let mut parts = trimmed.split('\t');
            let Some(tconst) = parts.next().map(str::trim).filter(|s| s.starts_with("tt")) else {
                continue;
            };
            let Some(avg_str) = parts.next() else {
                continue;
            };
            let Some(votes_str) = parts.next() else {
                continue;
            };
            let Ok(avg) = avg_str.trim().parse::<f64>() else {
                continue;
            };
            let Ok(votes) = votes_str.trim().parse::<i64>() else {
                continue;
            };
            stmt.execute(params![tconst, avg, votes])
                .map_err(|e| format!("Failed inserting imdb_ratings row '{tconst}': {e}"))?;
            count += 1;
        }
    }

    let now_ts = Utc::now().timestamp().to_string();
    tx.execute(
        "INSERT INTO imdb_sync_meta (key, value) VALUES ('ratings_last_synced_utc', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![now_ts],
    )
    .map_err(|e| format!("Failed updating imdb_sync_meta timestamp: {e}"))?;

    tx.commit()
        .map_err(|e| format!("Failed committing imdb_ratings transaction: {e}"))?;

    Ok(count)
}

/// Canonical cache key for SQLite `discover_cache` scoped by category, genre, and page.
pub fn discover_cache_key_for_genre(
    category: MediaCategory,
    genre: MediaGenre,
    page: u32,
) -> String {
    let cat_slug = match category {
        MediaCategory::All => "all",
        MediaCategory::Movies => "movies",
        MediaCategory::WebSeries => "tv",
        MediaCategory::Anime => "anime",
    };
    format!("discover:{cat_slug}:{}:page:{}", genre.slug(), page.max(1))
}

/// Isolated cache key in `discover_cache` for genre-based recommendation shelves.
pub fn related_cache_key(genre: MediaGenre) -> String {
    format!("related:{}:v1", genre.slug())
}

/// Canonical cache key for SQLite `discover_cache`.
#[allow(dead_code)]
pub fn discover_cache_key(category: MediaCategory, page: u32) -> String {
    discover_cache_key_for_genre(category, MediaGenre::All, page)
}

fn ensure_discover_cache_table(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS discover_cache (
            cache_key TEXT PRIMARY KEY,
            payload_json TEXT NOT NULL,
            updated_at INTEGER NOT NULL
        );",
    )
    .map_err(|e| format!("Failed preparing discover_cache table: {e}"))
}

fn save_discover_cache_on_conn(
    conn: &Connection,
    cache_key: &str,
    items: &[MediaItem],
) -> Result<(), String> {
    ensure_discover_cache_table(conn)?;
    let payload_json = serde_json::to_string(items)
        .map_err(|e| format!("Failed serializing discover cache payload: {e}"))?;
    let updated_at = Utc::now().timestamp();
    conn.execute(
        "INSERT INTO discover_cache (cache_key, payload_json, updated_at)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(cache_key) DO UPDATE SET
             payload_json = excluded.payload_json,
             updated_at = excluded.updated_at",
        params![cache_key, payload_json, updated_at],
    )
    .map_err(|e| format!("Failed saving discover cache '{cache_key}': {e}"))?;
    Ok(())
}

fn load_discover_cache_on_conn(
    conn: &Connection,
    cache_key: &str,
) -> Result<Option<Vec<MediaItem>>, String> {
    ensure_discover_cache_table(conn)?;
    let raw: Option<String> = conn
        .query_row(
            "SELECT payload_json FROM discover_cache WHERE cache_key = ?1 LIMIT 1",
            params![cache_key],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| format!("Failed querying discover cache '{cache_key}': {e}"))?;

    match raw {
        Some(json) => {
            let items: Vec<MediaItem> = serde_json::from_str(&json)
                .map_err(|e| format!("Failed parsing discover cache JSON: {e}"))?;
            if items.is_empty() {
                Ok(None)
            } else {
                Ok(Some(items))
            }
        }
        None => Ok(None),
    }
}

fn save_discover_cache_by_key_at_path(
    db_path: &Path,
    cache_key: &str,
    items: &[MediaItem],
) -> Result<(), String> {
    if items.is_empty() {
        return Ok(());
    }
    if let Some(parent) = db_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create database directory: {e}"))?;
        }
    }
    let conn = Connection::open(db_path)
        .map_err(|e| format!("Failed opening SQLite for discover cache save: {e}"))?;
    let _ = conn.pragma_update(None, "journal_mode", "WAL");
    let _ = conn.busy_timeout(std::time::Duration::from_secs(3));
    save_discover_cache_on_conn(&conn, cache_key, items)
}

fn load_discover_cache_by_key_at_path(
    db_path: &Path,
    cache_key: &str,
) -> Result<Option<Vec<MediaItem>>, String> {
    if !db_path.exists() {
        return Ok(None);
    }
    let conn = Connection::open(db_path)
        .map_err(|e| format!("Failed opening SQLite for discover cache read: {e}"))?;
    let _ = conn.busy_timeout(std::time::Duration::from_secs(3));
    load_discover_cache_on_conn(&conn, cache_key)
}

/// Persist a successful Discover response for offline/slow-network fallback.
pub fn save_discover_cache_at_path(
    db_path: &Path,
    category: MediaCategory,
    genre: MediaGenre,
    page: u32,
    items: &[MediaItem],
) -> Result<(), String> {
    let key = discover_cache_key_for_genre(category, genre, page);
    save_discover_cache_by_key_at_path(db_path, &key, items)
}

/// Load the last cached Discover items for `(category, genre, page)` if present.
pub fn load_discover_cache_at_path(
    db_path: &Path,
    category: MediaCategory,
    genre: MediaGenre,
    page: u32,
) -> Result<Option<Vec<MediaItem>>, String> {
    let key = discover_cache_key_for_genre(category, genre, page);
    load_discover_cache_by_key_at_path(db_path, &key)
}

/// Persist a recommendation shelf feed under an isolated `related:{genre}:v1` key.
pub fn save_related_cache_at_path(
    db_path: &Path,
    genre: MediaGenre,
    items: &[MediaItem],
) -> Result<(), String> {
    let key = related_cache_key(genre);
    save_discover_cache_by_key_at_path(db_path, &key, items)
}

/// Load cached recommendation shelf items under `related:{genre}:v1`.
pub fn load_related_cache_at_path(
    db_path: &Path,
    genre: MediaGenre,
) -> Result<Option<Vec<MediaItem>>, String> {
    let key = related_cache_key(genre);
    load_discover_cache_by_key_at_path(db_path, &key)
}

/// Fast read-only batch lookup helper for async background tasks.
pub fn lookup_imdb_ratings_at_path(
    db_path: &Path,
    ids: &[String],
) -> Result<HashMap<String, (f64, i64)>, String> {
    if ids.is_empty() || !db_path.exists() {
        return Ok(HashMap::new());
    }
    let conn = Connection::open(db_path)
        .map_err(|e| format!("Failed opening SQLite for ratings lookup: {e}"))?;
    let _ = conn.busy_timeout(std::time::Duration::from_secs(3));
    let mut map = HashMap::new();
    let Ok(mut stmt) = conn.prepare(
        "SELECT average_rating, num_votes FROM imdb_ratings WHERE tconst = ?1 LIMIT 1",
    ) else {
        return Ok(map);
    };
    for id in ids {
        let clean = id.trim();
        if clean.is_empty() || map.contains_key(clean) {
            continue;
        }
        if let Ok(Some(pair)) = stmt
            .query_row(params![clean], |row| {
                Ok((row.get::<_, f64>(0)?, row.get::<_, i64>(1)?))
            })
            .optional()
        {
            map.insert(clean.to_string(), pair);
        }
    }
    Ok(map)
}

/// Fast lookup of a saved `library` entry by IMDb ID or `(tmdb_id, media_type)` for async details loading.
pub fn load_library_item_at_path(
    db_path: &Path,
    imdb_id: &str,
    tmdb_id: i64,
    media_type: &str,
) -> Option<MediaItem> {
    if !db_path.exists() {
        return None;
    }
    let db = Database::open(db_path).ok()?;
    db.get_by_identity(imdb_id, tmdb_id, media_type)
        .ok()
        .flatten()
        .map(|entry| entry.to_media_item())
}

/// Persists `library.is_anime` (and `date_updated`) at `db_path` for async metadata backfills.
pub fn set_entry_is_anime_at_path(
    db_path: &Path,
    imdb_id: &str,
    tmdb_id: i64,
    media_type: &str,
    is_anime: bool,
) -> Option<LibraryEntry> {
    if !db_path.exists() {
        return None;
    }
    let db = Database::open(db_path).ok()?;
    db.set_entry_is_anime(imdb_id, tmdb_id, media_type, is_anime)
        .ok()
        .flatten()
}

pub fn utc_now_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, false)
}

fn collect_rows<I>(rows: I) -> Result<Vec<LibraryEntry>, String>
where
    I: Iterator<Item = rusqlite::Result<LibraryEntry>>,
{
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| format!("Failed decoding library row: {e}"))?);
    }
    Ok(out)
}

fn run_migrations(conn: &Connection) -> Result<(), String> {
    let mut existing_cols = HashSet::new();
    {
        let mut stmt = conn
            .prepare("PRAGMA table_info(library)")
            .map_err(|e| format!("Failed inspecting SQLite library columns: {e}"))?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(1))
            .map_err(|e| format!("Failed reading library table_info: {e}"))?;
        for col in rows {
            existing_cols.insert(col.map_err(|e| format!("Failed reading column name: {e}"))?);
        }
    }

    if !existing_cols.contains("imdb_id") {
        conn.execute(
            "ALTER TABLE library ADD COLUMN imdb_id TEXT NOT NULL DEFAULT ''",
            [],
        )
        .map_err(|e| format!("Failed adding imdb_id column: {e}"))?;
    }

    if !existing_cols.contains("imdb_rating") {
        conn.execute(
            "ALTER TABLE library ADD COLUMN imdb_rating REAL NOT NULL DEFAULT 0.0",
            [],
        )
        .map_err(|e| format!("Failed adding imdb_rating column: {e}"))?;
    }

    if !existing_cols.contains("paused_at_seconds") {
        if let Err(e) = conn.execute(
            "ALTER TABLE library ADD COLUMN paused_at_seconds INTEGER NOT NULL DEFAULT 0",
            [],
        ) {
            let msg = e.to_string().to_ascii_lowercase();
            if !msg.contains("duplicate column") {
                return Err(format!("Failed adding paused_at_seconds column: {e}"));
            }
        }
    }

    if !existing_cols.contains("season_episode_counts") {
        if let Err(e) = conn.execute(
            "ALTER TABLE library ADD COLUMN season_episode_counts TEXT NOT NULL DEFAULT '[]'",
            [],
        ) {
            let msg = e.to_string().to_ascii_lowercase();
            if !msg.contains("duplicate column") {
                return Err(format!("Failed adding season_episode_counts column: {e}"));
            }
        }
    }

    if !existing_cols.contains("season_episode_runtimes") {
        if let Err(e) = conn.execute(
            "ALTER TABLE library ADD COLUMN season_episode_runtimes TEXT NOT NULL DEFAULT '[]'",
            [],
        ) {
            let msg = e.to_string().to_ascii_lowercase();
            if !msg.contains("duplicate column") {
                return Err(format!("Failed adding season_episode_runtimes column: {e}"));
            }
        }
    }

    if !existing_cols.contains("watch_priority") {
        if let Err(e) = conn.execute(
            "ALTER TABLE library ADD COLUMN watch_priority INTEGER NOT NULL DEFAULT 0",
            [],
        ) {
            let msg = e.to_string().to_ascii_lowercase();
            if !msg.contains("duplicate column") {
                return Err(format!("Failed adding watch_priority column: {e}"));
            }
        }
    }

    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_library_imdb_id ON library(imdb_id)",
        [],
    )
    .map_err(|e| format!("Failed creating idx_library_imdb_id: {e}"))?;

    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS library_tombstones (
            item_key TEXT PRIMARY KEY,
            imdb_id TEXT NOT NULL DEFAULT '',
            tmdb_id INTEGER NOT NULL DEFAULT 0,
            media_type TEXT NOT NULL,
            deleted_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_tombstones_deleted_at ON library_tombstones(deleted_at);",
    )
    .map_err(|e| format!("Failed ensuring library_tombstones table: {e}"))?;

    conn.execute(
        "UPDATE library SET status = 'Watch Later' WHERE status = 'Plan to Watch'",
        [],
    )
    .map_err(|e| format!("Failed migrating legacy Plan to Watch statuses: {e}"))?;

    Ok(())
}

fn normalize_media_type(raw: &str) -> Option<String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "tv" => Some("tv".to_string()),
        "movie" => Some("movie".to_string()),
        _ => None,
    }
}

fn parse_iso_timestamp(raw: &str) -> Option<DateTime<Utc>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    DateTime::parse_from_rfc3339(trimmed)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

fn compare_iso_timestamps(a: &str, b: &str) -> Ordering {
    match (parse_iso_timestamp(a), parse_iso_timestamp(b)) {
        (Some(ta), Some(tb)) => ta.cmp(&tb),
        (Some(_), None) => Ordering::Greater,
        (None, Some(_)) => Ordering::Less,
        (None, None) => a.trim().cmp(b.trim()),
    }
}

fn is_tombstone_expired(deleted_at: &str, now: DateTime<Utc>) -> bool {
    let Some(dt) = parse_iso_timestamp(deleted_at) else {
        return false;
    };
    now.signed_duration_since(dt) > ChronoDuration::days(TOMBSTONE_RETENTION_DAYS)
}

fn tombstone_matches_identity(
    t: &DeletedLibraryItem,
    imdb_id: &str,
    tmdb_id: i64,
    media_type: &str,
) -> bool {
    let t_imdb = t.imdb_id.trim();
    let e_imdb = imdb_id.trim();
    if !t_imdb.is_empty() && !e_imdb.is_empty() && t_imdb == e_imdb {
        return true;
    }
    t.tmdb_id > 0 && tmdb_id > 0 && t.tmdb_id == tmdb_id && t.media_type == media_type
}

fn upsert_tombstone_on_conn(conn: &Connection, item: &DeletedLibraryItem) -> Result<(), String> {
    let item_key = canonical_media_key(&item.imdb_id, item.tmdb_id, &item.media_type);
    let existing_ts: Option<String> = conn
        .query_row(
            "SELECT deleted_at FROM library_tombstones WHERE item_key = ?1 LIMIT 1",
            params![item_key],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| format!("Failed checking existing tombstone: {e}"))?;

    if let Some(prev) = existing_ts {
        if compare_iso_timestamps(&prev, &item.deleted_at) != Ordering::Less {
            return Ok(());
        }
    }

    conn.execute(
        "INSERT INTO library_tombstones (item_key, imdb_id, tmdb_id, media_type, deleted_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(item_key) DO UPDATE SET
             imdb_id = CASE WHEN excluded.imdb_id != '' THEN excluded.imdb_id ELSE library_tombstones.imdb_id END,
             tmdb_id = CASE WHEN excluded.tmdb_id > 0 THEN excluded.tmdb_id ELSE library_tombstones.tmdb_id END,
             media_type = excluded.media_type,
             deleted_at = excluded.deleted_at",
        params![
            item_key,
            item.imdb_id.trim(),
            item.tmdb_id.max(0),
            item.media_type,
            item.deleted_at
        ],
    )
    .map_err(|e| format!("Failed saving tombstone: {e}"))?;
    Ok(())
}

fn count_watching_items_on_conn(conn: &Connection) -> Result<usize, String> {
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM library WHERE status = ?1",
            params![WatchStatus::Watching.as_str()],
            |row| row.get(0),
        )
        .map_err(|e| format!("Failed to count Watching items: {e}"))?;
    Ok(count.max(0) as usize)
}

fn resolve_watching_cap_status(
    conn: &Connection,
    desired: WatchStatus,
    already_watching: bool,
) -> Result<(WatchStatus, bool), String> {
    if desired == WatchStatus::Watching
        && !already_watching
        && count_watching_items_on_conn(conn)? >= crate::models::MAX_WATCHING_ITEMS
    {
        Ok((WatchStatus::WatchLater, true))
    } else {
        Ok((desired, false))
    }
}

fn clear_matching_tombstones_on_conn(
    conn: &Connection,
    imdb_id: &str,
    tmdb_id: i64,
    media_type: &str,
) -> Result<(), String> {
    let trimmed_imdb = imdb_id.trim();
    if !trimmed_imdb.is_empty() {
        conn.execute(
            "DELETE FROM library_tombstones WHERE imdb_id = ?1",
            params![trimmed_imdb],
        )
        .map_err(|e| format!("Failed clearing tombstone by imdb_id: {e}"))?;
    }
    if tmdb_id > 0 {
        conn.execute(
            "DELETE FROM library_tombstones WHERE tmdb_id = ?1 AND media_type = ?2",
            params![tmdb_id, media_type],
        )
        .map_err(|e| format!("Failed clearing tombstone by tmdb_id: {e}"))?;
    }
    Ok(())
}

fn load_all_tombstones_on_conn(conn: &Connection) -> Result<Vec<DeletedLibraryItem>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT imdb_id, tmdb_id, media_type, deleted_at
             FROM library_tombstones
             ORDER BY deleted_at DESC",
        )
        .map_err(|e| format!("Failed querying library_tombstones: {e}"))?;
    let rows = stmt
        .query_map([], |row| {
            Ok(DeletedLibraryItem {
                imdb_id: row.get(0)?,
                tmdb_id: row.get(1)?,
                media_type: row.get(2)?,
                deleted_at: row.get(3)?,
            })
        })
        .map_err(|e| format!("Failed mapping library_tombstones: {e}"))?;

    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| format!("Failed reading tombstone row: {e}"))?);
    }
    Ok(out)
}

fn load_active_tombstones_on_conn(conn: &Connection) -> Result<Vec<DeletedLibraryItem>, String> {
    let now = Utc::now();
    let all = load_all_tombstones_on_conn(conn)?;
    Ok(all
        .into_iter()
        .filter(|t| !is_tombstone_expired(&t.deleted_at, now))
        .collect())
}

fn prune_old_tombstones_on_conn(conn: &Connection) -> Result<(), String> {
    let now = Utc::now();
    let mut stmt = conn
        .prepare("SELECT item_key, deleted_at FROM library_tombstones")
        .map_err(|e| format!("Failed querying tombstones for prune: {e}"))?;
    let rows = stmt
        .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
        .map_err(|e| format!("Failed mapping tombstones for prune: {e}"))?;

    let mut expired_keys = Vec::new();
    for r in rows {
        let (key, deleted_at) = r.map_err(|e| format!("Failed reading tombstone prune row: {e}"))?;
        if is_tombstone_expired(&deleted_at, now) {
            expired_keys.push(key);
        }
    }
    drop(stmt);

    for key in expired_keys {
        conn.execute(
            "DELETE FROM library_tombstones WHERE item_key = ?1",
            params![key],
        )
        .map_err(|e| format!("Failed pruning old tombstone: {e}"))?;
    }
    Ok(())
}

fn parse_remote_sync_payload(
    remote_json: &str,
) -> Result<(Vec<LibraryEntry>, Vec<DeletedLibraryItem>), String> {
    let trimmed = remote_json.trim();
    if trimmed.is_empty() || trimmed == "{}" || trimmed == "null" {
        return Ok((Vec::new(), Vec::new()));
    }

    let value: serde_json::Value = serde_json::from_str(trimmed)
        .map_err(|e| format!("Invalid JSON in remote sync payload: {e}"))?;

    if let Some(arr) = value.as_array() {
        let items = arr
            .iter()
            .filter_map(|v| serde_json::from_value::<LibraryEntry>(v.clone()).ok())
            .collect();
        return Ok((items, Vec::new()));
    }

    let Some(obj) = value.as_object() else {
        return Err("Remote sync JSON must be an ExportEnvelope object or JSON array".to_string());
    };

    if obj.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }

    let raw_items = obj
        .get("items")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "Remote sync JSON must contain an 'items' array".to_string())?;
    let items = raw_items
        .iter()
        .filter_map(|v| serde_json::from_value::<LibraryEntry>(v.clone()).ok())
        .collect();

    let deleted_items = obj
        .get("deleted_items")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| serde_json::from_value::<DeletedLibraryItem>(v.clone()).ok())
                .collect()
        })
        .unwrap_or_default();

    Ok((items, deleted_items))
}

fn find_entry_by_imdb_in_tx(
    tx: &Transaction<'_>,
    imdb_id: &str,
) -> Result<Option<LibraryEntry>, String> {
    let trimmed = imdb_id.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let sql = format!("SELECT {SELECT_COLUMNS} FROM library WHERE imdb_id = ?1 LIMIT 1");
    tx.query_row(&sql, params![trimmed], row_to_entry)
        .optional()
        .map_err(|e| format!("Failed querying library entry by IMDb in sync: {e}"))
}

fn find_entry_by_tmdb_in_tx(
    tx: &Transaction<'_>,
    tmdb_id: i64,
    media_type: &str,
) -> Result<Option<LibraryEntry>, String> {
    if tmdb_id <= 0 {
        return Ok(None);
    }
    let sql = format!(
        "SELECT {SELECT_COLUMNS} FROM library WHERE tmdb_id = ?1 AND media_type = ?2 LIMIT 1"
    );
    tx.query_row(&sql, params![tmdb_id, media_type], row_to_entry)
        .optional()
        .map_err(|e| format!("Failed querying library entry by TMDB in sync: {e}"))
}

fn find_entry_in_tx(
    tx: &Transaction<'_>,
    imdb_id: &str,
    tmdb_id: i64,
    media_type: &str,
) -> Result<Option<LibraryEntry>, String> {
    if let Some(entry) = find_entry_by_imdb_in_tx(tx, imdb_id)? {
        return Ok(Some(entry));
    }
    find_entry_by_tmdb_in_tx(tx, tmdb_id, media_type)
}

fn should_remote_entry_win(local: &LibraryEntry, remote: &LibraryEntry) -> bool {
    match compare_iso_timestamps(&remote.date_updated, &local.date_updated) {
        Ordering::Greater => true,
        Ordering::Less => false,
        Ordering::Equal => {
            let remote_prog = (
                remote.current_season.max(1),
                remote.current_episode.max(0),
                remote.paused_at_seconds.max(0),
            );
            let local_prog = (
                local.current_season.max(1),
                local.current_episode.max(0),
                local.paused_at_seconds.max(0),
            );
            remote_prog > local_prog
        }
    }
}

fn merge_remote_winner(local: &LibraryEntry, remote: &LibraryEntry) -> LibraryEntry {
    let mut merged = remote.clone();
    if merged.imdb_id.trim().is_empty() && !local.imdb_id.trim().is_empty() {
        merged.imdb_id = local.imdb_id.clone();
    }
    if merged.tmdb_id <= 0 && local.tmdb_id > 0 {
        merged.tmdb_id = local.tmdb_id;
    }
    if merged.original_title.trim().is_empty() && !local.original_title.trim().is_empty() {
        merged.original_title = local.original_title.clone();
    }
    if merged.tagline.trim().is_empty() && !local.tagline.trim().is_empty() {
        merged.tagline = local.tagline.clone();
    }
    if merged.overview.trim().is_empty() && !local.overview.trim().is_empty() {
        merged.overview = local.overview.clone();
    }
    if merged.release_year.trim().is_empty() && !local.release_year.trim().is_empty() {
        merged.release_year = local.release_year.clone();
    }
    if merged.poster_path.trim().is_empty() && !local.poster_path.trim().is_empty() {
        merged.poster_path = local.poster_path.clone();
    }
    if merged.backdrop_path.trim().is_empty() && !local.backdrop_path.trim().is_empty() {
        merged.backdrop_path = local.backdrop_path.clone();
    }
    if merged.imdb_rating <= 0.0 && local.imdb_rating > 0.0 {
        merged.imdb_rating = local.imdb_rating;
    }
    if merged.tmdb_rating <= 0.0 && local.tmdb_rating > 0.0 {
        merged.tmdb_rating = local.tmdb_rating;
    }
    if merged.genres.is_empty() && !local.genres.is_empty() {
        merged.genres = local.genres.clone();
    }
    if merged.runtime <= 0 && local.runtime > 0 {
        merged.runtime = local.runtime;
    }
    if merged.total_seasons <= 0 && local.total_seasons > 0 {
        merged.total_seasons = local.total_seasons;
    }
    if merged.total_episodes <= 0 && local.total_episodes > 0 {
        merged.total_episodes = local.total_episodes;
    }
    if merged.season_episode_counts.is_empty() && !local.season_episode_counts.is_empty() {
        merged.season_episode_counts = local.season_episode_counts.clone();
    }
    if merged.season_episode_runtimes.is_empty() && !local.season_episode_runtimes.is_empty() {
        merged.season_episode_runtimes = local.season_episode_runtimes.clone();
    }
    if !local.date_added.trim().is_empty() {
        merged.date_added = local.date_added.clone();
    }
    merged
}

fn insert_entry_preserving_timestamps_in_tx(
    tx: &Transaction<'_>,
    entry: &LibraryEntry,
) -> Result<(), String> {
    let genres_json = serde_json::to_string(&entry.genres).unwrap_or_else(|_| "[]".to_string());
    let season_counts_json =
        serde_json::to_string(&entry.season_episode_counts).unwrap_or_else(|_| "[]".to_string());
    let season_runtimes_json =
        serde_json::to_string(&entry.season_episode_runtimes).unwrap_or_else(|_| "[]".to_string());
    let clamped_rating = entry.personal_rating.clamp(0, 10);
    let (clamped_season, clamped_episode) = if !entry.season_episode_counts.is_empty() {
        clamp_season_and_episode(
            entry.current_season,
            entry.current_episode,
            &entry.season_episode_counts,
            entry.total_seasons,
            entry.total_episodes,
        )
    } else {
        (
            entry.current_season.max(1),
            clamp_episode(entry.current_episode, entry.total_episodes),
        )
    };
    let clamped_paused = if entry.status == WatchStatus::Completed {
        0
    } else {
        entry.paused_at_seconds.max(0)
    };
    let effective_priority = if entry.status == WatchStatus::WatchLater {
        WatchPriority::from_i32(entry.watch_priority).as_i32()
    } else {
        0
    };
    let stored_tmdb_id = db_tmdb_id(&entry.imdb_id, entry.tmdb_id);

    tx.execute(
        "INSERT INTO library (
            tmdb_id, media_type, is_anime, title, original_title, tagline,
            overview, release_year, poster_path, backdrop_path, tmdb_rating,
            imdb_id, imdb_rating, genres, runtime, total_seasons, total_episodes,
            status, personal_rating, personal_notes, current_season,
            current_episode, date_added, date_updated, paused_at_seconds,
            season_episode_counts, season_episode_runtimes, watch_priority
        ) VALUES (
            ?1, ?2, ?3, ?4, ?5, ?6,
            ?7, ?8, ?9, ?10, ?11,
            ?12, ?13, ?14, ?15, ?16, ?17,
            ?18, ?19, ?20, ?21,
            ?22, ?23, ?24, ?25,
            ?26, ?27, ?28
        )",
        params![
            stored_tmdb_id,
            entry.media_type,
            if entry.is_anime { 1i64 } else { 0i64 },
            entry.title,
            entry.original_title,
            entry.tagline,
            entry.overview,
            entry.release_year,
            entry.poster_path,
            entry.backdrop_path,
            entry.tmdb_rating,
            entry.imdb_id,
            entry.imdb_rating,
            genres_json,
            entry.runtime,
            entry.total_seasons,
            entry.total_episodes,
            entry.status.as_str(),
            clamped_rating,
            entry.personal_notes,
            clamped_season,
            clamped_episode,
            entry.date_added,
            entry.date_updated,
            clamped_paused,
            season_counts_json,
            season_runtimes_json,
            effective_priority,
        ],
    )
    .map_err(|e| format!("Failed inserting synced entry '{}': {e}", entry.title))?;
    Ok(())
}

fn update_entry_preserving_timestamps_in_tx(
    tx: &Transaction<'_>,
    row_id: i64,
    entry: &LibraryEntry,
) -> Result<(), String> {
    let genres_json = serde_json::to_string(&entry.genres).unwrap_or_else(|_| "[]".to_string());
    let season_counts_json =
        serde_json::to_string(&entry.season_episode_counts).unwrap_or_else(|_| "[]".to_string());
    let season_runtimes_json =
        serde_json::to_string(&entry.season_episode_runtimes).unwrap_or_else(|_| "[]".to_string());
    let clamped_rating = entry.personal_rating.clamp(0, 10);
    let (clamped_season, clamped_episode) = if !entry.season_episode_counts.is_empty() {
        clamp_season_and_episode(
            entry.current_season,
            entry.current_episode,
            &entry.season_episode_counts,
            entry.total_seasons,
            entry.total_episodes,
        )
    } else {
        (
            entry.current_season.max(1),
            clamp_episode(entry.current_episode, entry.total_episodes),
        )
    };
    let clamped_paused = if entry.status == WatchStatus::Completed {
        0
    } else {
        entry.paused_at_seconds.max(0)
    };
    let effective_priority = if entry.status == WatchStatus::WatchLater {
        WatchPriority::from_i32(entry.watch_priority).as_i32()
    } else {
        0
    };
    let stored_tmdb_id = db_tmdb_id(&entry.imdb_id, entry.tmdb_id);

    tx.execute(
        "UPDATE library SET
            tmdb_id = ?1,
            media_type = ?2,
            is_anime = ?3,
            title = ?4,
            original_title = ?5,
            tagline = ?6,
            overview = ?7,
            release_year = ?8,
            poster_path = ?9,
            backdrop_path = ?10,
            tmdb_rating = ?11,
            imdb_id = ?12,
            imdb_rating = ?13,
            genres = ?14,
            runtime = ?15,
            total_seasons = ?16,
            total_episodes = ?17,
            status = ?18,
            personal_rating = ?19,
            personal_notes = ?20,
            current_season = ?21,
            current_episode = ?22,
            date_added = ?23,
            date_updated = ?24,
            paused_at_seconds = ?25,
            season_episode_counts = ?26,
            season_episode_runtimes = ?27,
            watch_priority = ?28
        WHERE id = ?29",
        params![
            stored_tmdb_id,
            entry.media_type,
            if entry.is_anime { 1i64 } else { 0i64 },
            entry.title,
            entry.original_title,
            entry.tagline,
            entry.overview,
            entry.release_year,
            entry.poster_path,
            entry.backdrop_path,
            entry.tmdb_rating,
            entry.imdb_id,
            entry.imdb_rating,
            genres_json,
            entry.runtime,
            entry.total_seasons,
            entry.total_episodes,
            entry.status.as_str(),
            clamped_rating,
            entry.personal_notes,
            clamped_season,
            clamped_episode,
            entry.date_added,
            entry.date_updated,
            clamped_paused,
            season_counts_json,
            season_runtimes_json,
            effective_priority,
            row_id,
        ],
    )
    .map_err(|e| format!("Failed updating synced entry '{}': {e}", entry.title))?;
    Ok(())
}

fn db_tmdb_id(imdb_id: &str, tmdb_id: i64) -> i64 {
    if tmdb_id > 0 {
        return tmdb_id;
    }
    let trimmed = imdb_id.trim();
    if trimmed.is_empty() {
        return 0;
    }
    if let Some(digits) = trimmed.strip_prefix("tt") {
        if let Ok(num) = digits.parse::<i64>() {
            if num > 0 {
                return -num;
            }
        }
    }
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in trimmed.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    let positive = ((hash & 0x7FFF_FFFF_FFFF_FFFF) as i64).max(1);
    -positive
}

fn merge_item_metadata_into_entry(cur: &mut LibraryEntry, item: &MediaItem) {
    cur.is_anime = cur.is_anime || item.is_anime;
    if !item.imdb_id.trim().is_empty() {
        cur.imdb_id = item.imdb_id.trim().to_string();
    }
    if item.tmdb_id > 0 {
        cur.tmdb_id = item.tmdb_id;
    }
    if !item.title.is_empty() {
        cur.title = item.title.clone();
    }
    if !item.original_title.is_empty() {
        cur.original_title = item.original_title.clone();
    }
    if !item.tagline.is_empty() {
        cur.tagline = item.tagline.clone();
    }
    if !item.overview.is_empty() {
        cur.overview = item.overview.clone();
    }
    if !item.release_year.is_empty() {
        cur.release_year = item.release_year.clone();
    }
    if !item.poster_path.is_empty() {
        cur.poster_path = item.poster_path.clone();
    }
    if !item.backdrop_path.is_empty() {
        cur.backdrop_path = item.backdrop_path.clone();
    }
    if item.imdb_rating > 0.0 {
        cur.imdb_rating = item.imdb_rating;
    }
    if item.tmdb_rating > 0.0 {
        cur.tmdb_rating = item.tmdb_rating;
    }
    if !item.data_source.is_empty() {
        cur.data_source = item.data_source.clone();
    }
    if !item.genres.is_empty() {
        cur.genres = item.genres.clone();
    }
    if item.runtime > 0
        && (cur.runtime <= 0
            || !crate::media_service::is_uniform_broadcast_slot_runtimes(
                &item.season_episode_runtimes,
            ))
    {
        cur.runtime = item.runtime;
    }
    if item.total_seasons > 0 {
        cur.total_seasons = item.total_seasons;
    }
    if item.total_episodes > 0 {
        cur.total_episodes = item.total_episodes;
    }
    if !item.season_episode_counts.is_empty() {
        cur.season_episode_counts = item.season_episode_counts.clone();
        cur.total_seasons = item.season_episode_counts.len() as i32;
        if cur.total_episodes <= 0 {
            let sum: i32 = item.season_episode_counts.iter().copied().sum();
            if sum > 0 {
                cur.total_episodes = sum;
            }
        }
    }
    if !item.season_episode_runtimes.is_empty()
        && (cur.season_episode_runtimes.is_empty()
            || crate::media_service::is_uniform_broadcast_slot_runtimes(
                &cur.season_episode_runtimes,
            )
            || !crate::media_service::is_uniform_broadcast_slot_runtimes(
                &item.season_episode_runtimes,
            ))
    {
        cur.season_episode_runtimes = item.season_episode_runtimes.clone();
    }
}

fn row_to_entry(row: &Row<'_>) -> rusqlite::Result<LibraryEntry> {
    let raw_tmdb_id: i64 = row.get(1)?;
    let tmdb_id = if raw_tmdb_id < 0 { 0 } else { raw_tmdb_id };
    let is_anime_int: i64 = row.get(3)?;
    let imdb_id: String = row.get(12)?;
    let imdb_rating: f64 = row.get(13)?;
    let genres_raw: String = row.get(14)?;
    let genres = serde_json::from_str::<serde_json::Value>(&genres_raw)
        .map(|v| parse_genres_value(&v))
        .unwrap_or_default();
    let status_str: String = row.get(18)?;
    let season_counts_raw: String = row.get(26).unwrap_or_else(|_| "[]".to_string());
    let season_episode_counts: Vec<i32> = serde_json::from_str(&season_counts_raw).unwrap_or_default();
    let season_runtimes_raw: String = row.get(27).unwrap_or_else(|_| "[]".to_string());
    let season_episode_runtimes: Vec<Vec<i32>> =
        serde_json::from_str(&season_runtimes_raw).unwrap_or_default();
    let data_source = infer_data_source(&imdb_id, tmdb_id);

    Ok(LibraryEntry {
        id: Some(row.get(0)?),
        imdb_id,
        tmdb_id,
        media_type: row.get(2)?,
        is_anime: is_anime_int != 0,
        title: row.get(4)?,
        original_title: row.get(5)?,
        tagline: row.get(6)?,
        overview: row.get(7)?,
        release_year: row.get(8)?,
        poster_path: row.get(9)?,
        backdrop_path: row.get(10)?,
        tmdb_rating: row.get(11)?,
        imdb_rating,
        data_source,
        genres,
        runtime: row.get(15)?,
        total_seasons: row.get(16)?,
        total_episodes: row.get(17)?,
        season_episode_counts,
        season_episode_runtimes,
        status: WatchStatus::from_str_lossy(&status_str),
        personal_rating: row.get(19)?,
        personal_notes: row.get(20)?,
        current_season: row.get(21)?,
        current_episode: row.get(22)?,
        date_added: row.get(23)?,
        date_updated: row.get(24)?,
        paused_at_seconds: row.get::<_, i32>(25).unwrap_or(0).max(0),
        watch_priority: WatchPriority::from_i32(row.get::<_, i32>(28).unwrap_or(0)).as_i32(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_tv_item(tmdb_id: i64, total_episodes: i32) -> MediaItem {
        MediaItem {
            imdb_id: String::new(),
            tmdb_id,
            media_type: "tv".to_string(),
            is_anime: true,
            title: "Frieren: Beyond Journey's End".to_string(),
            original_title: "葬送のフリーレン".to_string(),
            tagline: "The journey continues.".to_string(),
            overview: "An elven mage reflects on mortality.".to_string(),
            release_year: "2023".to_string(),
            poster_path: "/poster.jpg".to_string(),
            backdrop_path: "/backdrop.jpg".to_string(),
            imdb_rating: 0.0,
            tmdb_rating: 8.9,
            data_source: "TMDB Fallback".to_string(),
            genres: vec!["Animation".to_string(), "Adventure".to_string()],
            runtime: 24,
            total_seasons: 1,
            total_episodes,
            season_episode_counts: Vec::new(),
            season_episode_runtimes: Vec::new(),
            cast: Vec::new(),
            trailer_url: None,
            watch_providers: None,
            rotten_tomatoes: None,
            metacritic_score: None,
        }
    }

    fn sample_imdb_movie(imdb_id: &str, title: &str, imdb_rating: f64) -> MediaItem {
        MediaItem {
            imdb_id: imdb_id.to_string(),
            tmdb_id: 0,
            media_type: "movie".to_string(),
            is_anime: false,
            title: title.to_string(),
            original_title: title.to_string(),
            tagline: String::new(),
            overview: "IMDb overview".to_string(),
            release_year: "1994".to_string(),
            poster_path: "https://m.media-amazon.com/images/M/test._V1_SX500.jpg".to_string(),
            backdrop_path: String::new(),
            imdb_rating,
            tmdb_rating: 0.0,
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
        }
    }

    #[test]
    fn crud_and_date_added_preservation() {
        let db = Database::open_in_memory().unwrap();
        let item = sample_tv_item(209867, 28);

        let inserted = db
            .upsert_from_media_item(&item, WatchStatus::Watching)
            .unwrap();
        assert_eq!(inserted.status, WatchStatus::Watching);
        assert_eq!(inserted.genres, vec!["Animation", "Adventure"]);
        assert!(!inserted.date_added.is_empty());

        let mut modified = inserted.clone();
        modified.personal_rating = 10;
        modified.personal_notes = "Masterpiece".to_string();
        modified.status = WatchStatus::Completed;
        modified.date_added = "2020-01-01T00:00:00+00:00".to_string(); // should preserve existing DB date_added

        let updated = db.upsert_entry(&modified).unwrap();
        assert_eq!(updated.date_added, inserted.date_added);
        assert_eq!(updated.personal_rating, 10);
        assert_eq!(updated.status, WatchStatus::Completed);

        let (total, counts) = db.counts_by_status().unwrap();
        assert_eq!(total, 1);
        assert_eq!(counts.get(&WatchStatus::Completed), Some(&1));

        assert!(db.remove_entry(209867, "tv").unwrap());
        assert!(db.get_by_tmdb(209867, "tv").unwrap().is_none());
    }

    #[test]
    fn increment_episode_clamps_to_total_episodes() {
        let db = Database::open_in_memory().unwrap();
        let item = sample_tv_item(100, 3);
        let mut entry = db
            .upsert_from_media_item(&item, WatchStatus::Watching)
            .unwrap();
        entry.current_episode = 2;
        db.upsert_entry(&entry).unwrap();

        let e1 = db.increment_episode(100, "tv").unwrap().unwrap();
        assert_eq!(e1.current_episode, 3);

        // Should clamp at 3 and never go to 4
        let e2 = db.increment_episode(100, "tv").unwrap().unwrap();
        assert_eq!(e2.current_episode, 3);

        // Unknown total_episodes (0) increments without upper cap
        let item_unknown = sample_tv_item(101, 0);
        db.upsert_from_media_item(&item_unknown, WatchStatus::Watching)
            .unwrap();
        let u1 = db.increment_episode(101, "tv").unwrap().unwrap();
        assert_eq!(u1.current_episode, 1);

        // Multi-season show with season_episode_counts = [10, 8]:
        // Completing S1 Ep 10 clamps at 10 and keeps status Watching (does NOT mark Completed).
        // Completing S2 Ep 8 clamps at 8 and transitions status to Completed.
        let mut multi = sample_tv_item(102, 18);
        multi.total_seasons = 2;
        multi.season_episode_counts = vec![10, 8];
        multi.season_episode_runtimes = vec![vec![2700; 10], vec![3120; 8]];
        let mut multi_entry = db
            .upsert_from_media_item(&multi, WatchStatus::Watching)
            .unwrap();
        assert_eq!(multi_entry.season_episode_counts, vec![10, 8]);
        assert_eq!(multi_entry.episode_duration_seconds(1, 2), 2700);
        assert_eq!(multi_entry.episode_duration_seconds(2, 1), 3120);
        multi_entry.current_season = 1;
        multi_entry.current_episode = 9;
        db.upsert_entry(&multi_entry).unwrap();

        let s1_fin = db.increment_episode(102, "tv").unwrap().unwrap();
        assert_eq!(s1_fin.current_season, 1);
        assert_eq!(s1_fin.current_episode, 10);
        assert_eq!(s1_fin.status, WatchStatus::Watching);

        // Next +1 Ep stays clamped at S1 Ep 10
        let s1_clamped = db.increment_episode(102, "tv").unwrap().unwrap();
        assert_eq!(s1_clamped.current_episode, 10);
        assert_eq!(s1_clamped.status, WatchStatus::Watching);

        // Incoming update with empty season_episode_counts/runtimes preserves stored data
        let mut empty_counts_update = s1_clamped.clone();
        empty_counts_update.season_episode_counts = Vec::new();
        empty_counts_update.season_episode_runtimes = Vec::new();
        empty_counts_update.current_season = 2;
        empty_counts_update.current_episode = 7;
        let saved_s2 = db.upsert_entry(&empty_counts_update).unwrap();
        assert_eq!(saved_s2.season_episode_counts, vec![10, 8]);
        assert_eq!(saved_s2.episode_duration_seconds(2, 7), 3120);

        // Completing S2 Ep 8 transitions to Completed
        let s2_fin = db.increment_episode(102, "tv").unwrap().unwrap();
        assert_eq!(s2_fin.current_season, 2);
        assert_eq!(s2_fin.current_episode, 8);
        assert_eq!(s2_fin.status, WatchStatus::Completed);
    }

    #[test]
    fn json_export_import_round_trip_and_raw_array() {
        let db = Database::open_in_memory().unwrap();
        let item = sample_tv_item(555, 12);
        let mut entry = db
            .upsert_from_media_item(&item, WatchStatus::WatchLater)
            .unwrap();
        entry.personal_rating = 9;
        entry.personal_notes = "Great soundtrack".to_string();
        entry.current_season = 2;
        entry.current_episode = 5;
        db.upsert_entry(&entry).unwrap();

        let export_path = std::env::temp_dir().join(format!(
            "cinevault_export_test_{}.json",
            std::process::id()
        ));
        let count = db.export_json(&export_path).unwrap();
        assert_eq!(count, 1);

        let raw_json = fs::read_to_string(&export_path).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&raw_json).unwrap();
        assert_eq!(parsed["app"], "CineVault");
        assert_eq!(parsed["version"], 2);
        assert_eq!(parsed["count"], 1);
        assert!(parsed["exported_at"].as_str().is_some());
        assert!(parsed["deleted_items"].is_array());

        let mut db2 = Database::open_in_memory().unwrap();
        let (imported, skipped) = db2.import_json(&export_path).unwrap();
        assert_eq!(imported, 1);
        assert_eq!(skipped, 0);

        let loaded = db2.get_by_tmdb(555, "tv").unwrap().unwrap();
        assert_eq!(loaded.title, "Frieren: Beyond Journey's End");
        assert_eq!(loaded.personal_rating, 9);
        assert_eq!(loaded.current_episode, 5);
        assert!(loaded.is_anime);

        // Also test importing a raw JSON array directly (with integer is_anime & legacy Plan to Watch)
        let raw_array = r#"[{
            "tmdb_id": 777,
            "media_type": "movie",
            "is_anime": 0,
            "title": "Inception",
            "status": "Completed",
            "personal_rating": 10
        }, {
            "tmdb_id": 778,
            "media_type": "movie",
            "is_anime": 0,
            "title": "Interstellar",
            "status": "Plan to Watch",
            "personal_rating": 0
        }]"#;
        let (imp2, skip2) = db2.import_json_str(raw_array).unwrap();
        assert_eq!(imp2, 2);
        assert_eq!(skip2, 0);
        let m = db2.get_by_tmdb(777, "movie").unwrap().unwrap();
        assert_eq!(m.title, "Inception");
        assert_eq!(m.status, WatchStatus::Completed);
        let m2 = db2.get_by_tmdb(778, "movie").unwrap().unwrap();
        assert_eq!(m2.status, WatchStatus::WatchLater);

        let _ = fs::remove_file(&export_path);
    }

    #[test]
    fn legacy_database_migration_preserves_rows_and_adds_imdb_columns() {
        let conn = Connection::open_in_memory().unwrap();
        // Create legacy schema without imdb_id / imdb_rating columns
        conn.execute_batch(
            "CREATE TABLE library (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                tmdb_id INTEGER NOT NULL,
                media_type TEXT NOT NULL,
                is_anime INTEGER NOT NULL DEFAULT 0,
                title TEXT NOT NULL,
                original_title TEXT NOT NULL DEFAULT '',
                tagline TEXT NOT NULL DEFAULT '',
                overview TEXT NOT NULL DEFAULT '',
                release_year TEXT NOT NULL DEFAULT '',
                poster_path TEXT NOT NULL DEFAULT '',
                backdrop_path TEXT NOT NULL DEFAULT '',
                tmdb_rating REAL NOT NULL DEFAULT 0.0,
                genres TEXT NOT NULL DEFAULT '[]',
                runtime INTEGER NOT NULL DEFAULT 0,
                total_seasons INTEGER NOT NULL DEFAULT 0,
                total_episodes INTEGER NOT NULL DEFAULT 0,
                status TEXT NOT NULL DEFAULT 'Watch Later',
                personal_rating INTEGER NOT NULL DEFAULT 0,
                personal_notes TEXT NOT NULL DEFAULT '',
                current_season INTEGER NOT NULL DEFAULT 1,
                current_episode INTEGER NOT NULL DEFAULT 0,
                date_added TEXT NOT NULL,
                date_updated TEXT NOT NULL,
                UNIQUE(tmdb_id, media_type)
            );
            INSERT INTO library (
                tmdb_id, media_type, title, tmdb_rating, status, personal_rating,
                personal_notes, date_added, date_updated
            ) VALUES (
                27205, 'movie', 'Inception', 8.4, 'Completed', 10,
                'Legacy note', '2025-01-01T00:00:00Z', '2025-01-01T00:00:00Z'
            );
            INSERT INTO library (
                tmdb_id, media_type, title, tmdb_rating, status, personal_rating,
                personal_notes, date_added, date_updated
            ) VALUES (
                157336, 'movie', 'Interstellar', 8.7, 'Plan to Watch', 0,
                '', '2025-01-02T00:00:00Z', '2025-01-02T00:00:00Z'
            );",
        )
        .unwrap();

        run_migrations(&conn).unwrap();
        let db = Database { conn };

        let migrated = db.get_by_tmdb(157336, "movie").unwrap().unwrap();
        assert_eq!(migrated.status, WatchStatus::WatchLater);

        // Existing row preserved intact
        let legacy = db.get_by_tmdb(27205, "movie").unwrap().unwrap();
        assert_eq!(legacy.title, "Inception");
        assert_eq!(legacy.personal_rating, 10);
        assert_eq!(legacy.personal_notes, "Legacy note");
        assert_eq!(legacy.imdb_id, "");
        assert_eq!(legacy.imdb_rating, 0.0);

        // New IMDb-only items (tmdb_id = 0) coexist without UNIQUE(tmdb_id, media_type) collision
        let shawshank = sample_imdb_movie("tt0111161", "The Shawshank Redemption", 9.3);
        let dark_knight = sample_imdb_movie("tt0468569", "The Dark Knight", 9.0);
        db.upsert_from_media_item(&shawshank, WatchStatus::Completed)
            .unwrap();
        db.upsert_from_media_item(&dark_knight, WatchStatus::Watching)
            .unwrap();

        let s_loaded = db.get_by_imdb("tt0111161").unwrap().unwrap();
        assert_eq!(s_loaded.tmdb_id, 0);
        assert_eq!(s_loaded.imdb_rating, 9.3);
        let dk_loaded = db.get_by_imdb("tt0468569").unwrap().unwrap();
        assert_eq!(dk_loaded.tmdb_id, 0);
        assert_eq!(dk_loaded.imdb_rating, 9.0);

        // Backfilling legacy row with imdb_id keeps personal notes & rating intact
        let mut inception_enriched = legacy.to_media_item();
        inception_enriched.imdb_id = "tt1375666".to_string();
        inception_enriched.imdb_rating = 8.8;
        let updated = db
            .backfill_metadata_if_present(&inception_enriched)
            .unwrap()
            .unwrap();
        assert_eq!(updated.imdb_id, "tt1375666");
        assert_eq!(updated.imdb_rating, 8.8);
        assert_eq!(updated.personal_notes, "Legacy note");
        assert_eq!(updated.personal_rating, 10);

        let idx = db.status_index().unwrap();
        assert_eq!(idx.by_imdb.get("tt1375666"), Some(&WatchStatus::Completed));
        assert_eq!(idx.by_imdb.get("tt0111161"), Some(&WatchStatus::Completed));
        assert_eq!(idx.by_imdb.get("tt0468569"), Some(&WatchStatus::Watching));
    }

    #[test]
    fn backfill_metadata_replaces_stale_uniform_broadcast_slot_runtimes() {
        let db = Database::open_in_memory().unwrap();
        let stale = LibraryEntry {
            id: None,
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
            tmdb_rating: 0.0,
            imdb_rating: 8.2,
            data_source: "IMDb".to_string(),
            genres: vec!["Crime".to_string()],
            runtime: 60,
            total_seasons: 1,
            total_episodes: 4,
            season_episode_counts: vec![4],
            season_episode_runtimes: vec![vec![3600, 3600, 3600, 3600]],
            status: WatchStatus::Watching,
            current_season: 1,
            current_episode: 1,
            paused_at_seconds: 120,
            watch_priority: 0,
            personal_rating: 0,
            personal_notes: String::new(),
            date_added: String::new(),
            date_updated: String::new(),
        };
        db.upsert_entry(&stale).unwrap();

        let mut fresh = stale.to_media_item();
        fresh.runtime = 43;
        fresh.season_episode_runtimes = vec![vec![2580, 2580, 2640, 2580]];

        let updated = db
            .backfill_metadata_if_present(&fresh)
            .unwrap()
            .expect("entry should be found and updated");
        assert_eq!(updated.runtime, 43);
        assert_eq!(
            updated.season_episode_runtimes,
            vec![vec![2580, 2580, 2640, 2580]]
        );
        assert_eq!(updated.paused_at_seconds, 120);
    }

    #[test]
    fn gzip_ratings_tsv_bulk_sync_and_7_day_ttl_check() {
        use flate2::write::GzEncoder;
        use flate2::Compression;
        use std::io::Write;

        let mut db = Database::open_in_memory().unwrap();
        assert!(db.needs_imdb_ratings_sync().unwrap());

        let tsv = "tconst\taverageRating\tnumVotes\ntt0111161\t9.3\t2950000\ntt0903747\t9.5\t2200000\ntt33764258\t8.4\t15000\n";
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(tsv.as_bytes()).unwrap();
        let gz_bytes = encoder.finish().unwrap();

        let count = sync_imdb_ratings_on_conn(&mut db.conn, std::io::Cursor::new(gz_bytes)).unwrap();
        assert_eq!(count, 3);
        assert!(!db.needs_imdb_ratings_sync().unwrap());

        assert_eq!(db.get_imdb_rating("tt0111161").unwrap(), Some((9.3, 2950000)));
        assert_eq!(db.get_imdb_rating("tt33764258").unwrap(), Some((8.4, 15000)));

        let batch = db
            .get_imdb_ratings_batch(&["tt0903747".to_string(), "tt9999999".to_string()])
            .unwrap();
        assert_eq!(batch.get("tt0903747"), Some(&(9.5, 2200000)));
        assert!(!batch.contains_key("tt9999999"));

        // Simulate 8 days old sync -> needs refresh
        let eight_days_ago = (Utc::now().timestamp() - 8 * 24 * 3600).to_string();
        db.conn
            .execute(
                "UPDATE imdb_sync_meta SET value = ?1 WHERE key = 'ratings_last_synced_utc'",
                params![eight_days_ago],
            )
            .unwrap();
        assert!(db.needs_imdb_ratings_sync().unwrap());
    }

    #[test]
    fn discover_cache_round_trip_persistence_and_updates() {
        let db = Database::open_in_memory().unwrap();
        let key_movies = discover_cache_key(MediaCategory::Movies, 1);
        let key_anime = discover_cache_key(MediaCategory::Anime, 1);

        assert_eq!(db.load_discover_cache(&key_movies).unwrap(), None);

        let initial_items = vec![
            sample_imdb_movie("tt0111161", "The Shawshank Redemption", 9.3),
            sample_imdb_movie("tt0468569", "The Dark Knight", 9.0),
        ];
        db.save_discover_cache(&key_movies, &initial_items).unwrap();

        let loaded = db
            .load_discover_cache(&key_movies)
            .unwrap()
            .expect("cached movies should load");
        assert_eq!(loaded, initial_items);
        assert_eq!(db.load_discover_cache(&key_anime).unwrap(), None);

        let updated_items = vec![sample_imdb_movie("tt1375666", "Inception", 8.8)];
        db.save_discover_cache(&key_movies, &updated_items).unwrap();
        let reloaded = db
            .load_discover_cache(&key_movies)
            .unwrap()
            .expect("updated cache should replace old payload");
        assert_eq!(reloaded, updated_items);

        // Path-based helper round-trip + genre cache isolation
        let tmp_path = std::env::temp_dir().join(format!(
            "cinevault_discover_cache_test_{}.db",
            std::process::id()
        ));
        let _ = fs::remove_file(&tmp_path);
        assert_eq!(
            load_discover_cache_at_path(&tmp_path, MediaCategory::WebSeries, MediaGenre::All, 2)
                .unwrap(),
            None
        );
        save_discover_cache_at_path(
            &tmp_path,
            MediaCategory::WebSeries,
            MediaGenre::All,
            2,
            &initial_items,
        )
        .unwrap();
        save_discover_cache_at_path(
            &tmp_path,
            MediaCategory::WebSeries,
            MediaGenre::SciFi,
            2,
            &updated_items,
        )
        .unwrap();
        let disk_loaded =
            load_discover_cache_at_path(&tmp_path, MediaCategory::WebSeries, MediaGenre::All, 2)
                .unwrap()
                .expect("disk cache should load");
        assert_eq!(disk_loaded, initial_items);
        let scifi_loaded =
            load_discover_cache_at_path(&tmp_path, MediaCategory::WebSeries, MediaGenre::SciFi, 2)
                .unwrap()
                .expect("genre-scoped cache should load independently");
        assert_eq!(scifi_loaded, updated_items);
        assert_eq!(
            discover_cache_key_for_genre(MediaCategory::Movies, MediaGenre::SciFi, 1),
            "discover:movies:sci-fi:page:1"
        );
        assert_ne!(
            discover_cache_key_for_genre(MediaCategory::Movies, MediaGenre::SciFi, 1),
            discover_cache_key_for_genre(MediaCategory::Movies, MediaGenre::All, 1)
        );
        let _ = fs::remove_file(&tmp_path);
    }

    #[test]
    fn paused_at_seconds_persists_round_trips_and_resets_on_episode_or_completion() {
        let db = Database::open_in_memory().unwrap();
        let show = sample_tv_item(9901, 12);
        let mut saved = db.upsert_from_media_item(&show, WatchStatus::Watching).unwrap();
        assert_eq!(saved.paused_at_seconds, 0);

        saved.paused_at_seconds = 4465;
        let updated = db.upsert_entry(&saved).unwrap();
        assert_eq!(updated.paused_at_seconds, 4465);

        // JSON export & import round-trip preserves paused_at_seconds
        let export_path = std::env::temp_dir().join(format!(
            "cinevault_paused_export_test_{}.json",
            std::process::id()
        ));
        db.export_json(&export_path).unwrap();
        let exported_json = fs::read_to_string(&export_path).unwrap();
        let _ = fs::remove_file(&export_path);

        let mut db2 = Database::open_in_memory().unwrap();
        let (imported, _) = db2.import_json_str(&exported_json).unwrap();
        assert_eq!(imported, 1);
        let restored = db2.get_by_tmdb(9901, "tv").unwrap().unwrap();
        assert_eq!(restored.paused_at_seconds, 4465);

        // increment_episode resets paused_at_seconds to 0
        let advanced = db.increment_episode(9901, "tv").unwrap().unwrap();
        assert_eq!(advanced.current_episode, 1);
        assert_eq!(advanced.paused_at_seconds, 0);

        // Setting status to Completed resets paused_at_seconds to 0
        let mut paused_again = advanced;
        paused_again.paused_at_seconds = 872;
        db.upsert_entry(&paused_again).unwrap();
        db.update_status(9901, "tv", WatchStatus::Completed).unwrap();
        let completed = db.get_by_tmdb(9901, "tv").unwrap().unwrap();
        assert_eq!(completed.paused_at_seconds, 0);
    }

    #[test]
    fn library_status_index_is_completed_matches_only_completed_by_imdb_or_tmdb() {
        let mut idx = LibraryStatusIndex::default();
        idx.by_imdb
            .insert("tt1375666".to_string(), WatchStatus::Completed);
        idx.by_tmdb
            .insert((1396, "tv".to_string()), WatchStatus::Completed);
        idx.by_imdb
            .insert("tt0000001".to_string(), WatchStatus::Watching);
        idx.by_imdb
            .insert("tt0000002".to_string(), WatchStatus::WatchLater);
        idx.by_imdb
            .insert("tt0000003".to_string(), WatchStatus::WatchLater);
        idx.by_imdb
            .insert("tt0000004".to_string(), WatchStatus::OnHold);
        idx.by_imdb
            .insert("tt0000005".to_string(), WatchStatus::Dropped);

        let make_item = |imdb_id: &str, tmdb_id: i64, media_type: &str, is_anime: bool| MediaItem {
            imdb_id: imdb_id.to_string(),
            tmdb_id,
            media_type: media_type.to_string(),
            is_anime,
            title: "Test".to_string(),
            original_title: String::new(),
            tagline: String::new(),
            overview: String::new(),
            release_year: String::new(),
            poster_path: String::new(),
            backdrop_path: String::new(),
            imdb_rating: 0.0,
            tmdb_rating: 0.0,
            data_source: String::new(),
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

        // Matched by imdb_id -> Completed
        assert!(idx.is_completed(&make_item("tt1375666", 0, "movie", false)));
        // Matched by (tmdb_id, media_type) -> Completed
        assert!(idx.is_completed(&make_item("", 1396, "tv", false)));
        assert!(idx.is_completed(&make_item("", 1396, "tv", true)));

        // Non-completed statuses & unsaved -> false
        for non_completed_id in [
            "tt0000001",
            "tt0000002",
            "tt0000003",
            "tt0000004",
            "tt0000005",
            "tt9999999",
        ] {
            assert!(!idx.is_completed(&make_item(non_completed_id, 0, "movie", false)));
        }
        assert!(!idx.is_completed(&make_item("", 1396, "movie", false)));
    }

    #[test]
    fn merge_remote_sync_resolves_timestamps_ties_metadata_and_tombstones() {
        let mut desktop_db = Database::open_in_memory().unwrap();
        let now = Utc::now();
        let t_old = (now - ChronoDuration::hours(5)).to_rfc3339_opts(SecondsFormat::Secs, true);
        let t_mid = (now - ChronoDuration::hours(2)).to_rfc3339_opts(SecondsFormat::Secs, true);
        let t_new = (now - ChronoDuration::hours(1)).to_rfc3339_opts(SecondsFormat::Secs, true);

        // 1. Desktop has Frieren (TMDB 209867) at ep 3, t_old, WITH poster/backdrop/overview
        let mut frieren_local = sample_tv_item(209867, 28).to_library_entry(WatchStatus::Watching);
        frieren_local.current_episode = 3;
        frieren_local.date_added = t_old.clone();
        frieren_local.date_updated = t_old.clone();
        desktop_db
            .conn
            .execute("DELETE FROM library", [])
            .unwrap();
        {
            let tx = desktop_db.conn.transaction().unwrap();
            insert_entry_preserving_timestamps_in_tx(&tx, &frieren_local).unwrap();

            // 2. Desktop has Shawshank (tt0111161) updated recently at t_new (newer than mobile's t_old)
            let mut shawshank_local =
                sample_imdb_movie("tt0111161", "The Shawshank Redemption", 9.3)
                    .to_library_entry(WatchStatus::Completed);
            shawshank_local.personal_rating = 10;
            shawshank_local.date_added = t_old.clone();
            shawshank_local.date_updated = t_new.clone();
            insert_entry_preserving_timestamps_in_tx(&tx, &shawshank_local).unwrap();

            // 3. Desktop has Dark Knight (tt0468569) at t_old -> will be deleted by mobile tombstone at t_mid
            let mut dk_local = sample_imdb_movie("tt0468569", "The Dark Knight", 9.0)
                .to_library_entry(WatchStatus::WatchLater);
            dk_local.date_added = t_old.clone();
            dk_local.date_updated = t_old.clone();
            insert_entry_preserving_timestamps_in_tx(&tx, &dk_local).unwrap();

            // 4. Desktop has a tie-breaker item (TMDB 333) at t_mid, ep 4
            let mut tie_local = sample_tv_item(333, 24).to_library_entry(WatchStatus::Watching);
            tie_local.title = "Tie Show".to_string();
            tie_local.current_episode = 4;
            tie_local.date_added = t_old.clone();
            tie_local.date_updated = t_mid.clone();
            insert_entry_preserving_timestamps_in_tx(&tx, &tie_local).unwrap();

            // 5. Desktop deleted Severance (tt9000001) at t_new -> blocks stale remote at t_old
            let stale_tombstone = DeletedLibraryItem {
                imdb_id: "tt9000001".to_string(),
                tmdb_id: 0,
                media_type: "tv".to_string(),
                deleted_at: t_new.clone(),
            };
            upsert_tombstone_on_conn(&tx, &stale_tombstone).unwrap();

            tx.commit().unwrap();
        }

        // Mobile remote envelope:
        // - Frieren updated at t_new to ep 8, paused_at_seconds 615, but mobile omitted poster/backdrop/overview
        // - Shawshank older at t_old (status Watching) -> desktop wins
        // - Tie Show at exact same t_mid, but ep 7 -> mobile wins tie-breaker
        // - Andor (tt9000002) new item from mobile
        // - Severance (tt9000001) stale at t_old -> blocked by desktop's t_new tombstone
        // - Deleted Dark Knight at t_mid (> desktop t_old) + Deleted Shawshank at t_mid (< desktop t_new, ignored!)
        let mut frieren_remote = frieren_local.clone();
        frieren_remote.current_episode = 8;
        frieren_remote.paused_at_seconds = 615;
        frieren_remote.poster_path.clear();
        frieren_remote.backdrop_path.clear();
        frieren_remote.overview.clear();
        frieren_remote.date_updated = t_new.clone();

        let mut shawshank_remote = sample_imdb_movie("tt0111161", "The Shawshank Redemption", 9.3)
            .to_library_entry(WatchStatus::Watching);
        shawshank_remote.personal_rating = 7;
        shawshank_remote.date_updated = t_old.clone();

        let mut tie_remote = sample_tv_item(333, 24).to_library_entry(WatchStatus::Watching);
        tie_remote.title = "Tie Show".to_string();
        tie_remote.current_episode = 7;
        tie_remote.date_updated = t_mid.clone();

        let mut andor_remote = sample_imdb_movie("tt9000002", "Andor", 8.4)
            .to_library_entry(WatchStatus::Watching);
        andor_remote.media_type = "tv".to_string();
        andor_remote.date_added = t_mid.clone();
        andor_remote.date_updated = t_mid.clone();

        let mut severance_remote = sample_imdb_movie("tt9000001", "Severance", 8.7)
            .to_library_entry(WatchStatus::Watching);
        severance_remote.media_type = "tv".to_string();
        severance_remote.date_updated = t_old.clone();

        let remote_envelope = ExportEnvelope {
            app: "CineVault".to_string(),
            version: 2,
            exported_at: t_new.clone(),
            count: 5,
            items: vec![
                frieren_remote,
                shawshank_remote,
                tie_remote,
                andor_remote,
                severance_remote,
            ],
            deleted_items: vec![
                DeletedLibraryItem {
                    imdb_id: "tt0468569".to_string(),
                    tmdb_id: 0,
                    media_type: "movie".to_string(),
                    deleted_at: t_mid.clone(),
                },
                DeletedLibraryItem {
                    imdb_id: "tt0111161".to_string(),
                    tmdb_id: 0,
                    media_type: "movie".to_string(),
                    deleted_at: t_mid,
                },
            ],
        };
        let remote_json = serde_json::to_string_pretty(&remote_envelope).unwrap();

        let (pulled, deleted, merged_json) = desktop_db.merge_remote_sync(&remote_json).unwrap();
        assert_eq!(pulled, 3); // Frieren + Tie Show + Andor
        assert_eq!(deleted, 1); // Dark Knight

        // Verify Frieren got mobile progress AND kept desktop metadata
        let frieren_after = desktop_db.get_by_tmdb(209867, "tv").unwrap().unwrap();
        assert_eq!(frieren_after.current_episode, 8);
        assert_eq!(frieren_after.paused_at_seconds, 615);
        assert_eq!(frieren_after.poster_path, "/poster.jpg");
        assert_eq!(frieren_after.backdrop_path, "/backdrop.jpg");
        assert_eq!(frieren_after.overview, "An elven mage reflects on mortality.");

        // Verify Shawshank kept desktop's newer edit despite remote older item + older delete
        let shawshank_after = desktop_db.get_by_imdb("tt0111161").unwrap().unwrap();
        assert_eq!(shawshank_after.status, WatchStatus::Completed);
        assert_eq!(shawshank_after.personal_rating, 10);

        // Verify Tie Show picked higher episode count
        let tie_after = desktop_db.get_by_tmdb(333, "tv").unwrap().unwrap();
        assert_eq!(tie_after.current_episode, 7);

        // Verify Andor was inserted and Dark Knight deleted and Severance stayed deleted
        assert!(desktop_db.get_by_imdb("tt9000002").unwrap().is_some());
        assert!(desktop_db.get_by_imdb("tt0468569").unwrap().is_none());
        assert!(desktop_db.get_by_imdb("tt9000001").unwrap().is_none());

        // Merged JSON is valid v2 envelope
        let parsed_merged: ExportEnvelope = serde_json::from_str(&merged_json).unwrap();
        assert_eq!(parsed_merged.version, 2);
        assert_eq!(parsed_merged.items.len(), 4);
        assert_eq!(parsed_merged.count, 4);
        assert!(parsed_merged
            .deleted_items
            .iter()
            .any(|d| d.imdb_id == "tt0468569"));
    }

    #[test]
    fn delete_entry_records_and_prunes_90_day_tombstones_and_v1_compat() {
        let mut db = Database::open_in_memory().unwrap();

        // Insert a stale tombstone (100 days old) directly
        let expired_ts =
            (Utc::now() - ChronoDuration::days(100)).to_rfc3339_opts(SecondsFormat::Secs, true);
        upsert_tombstone_on_conn(
            &db.conn,
            &DeletedLibraryItem {
                imdb_id: "tt0000099".to_string(),
                tmdb_id: 0,
                media_type: "movie".to_string(),
                deleted_at: expired_ts,
            },
        )
        .unwrap();

        // Add & delete a real entry -> records fresh tombstone and prunes >90d tombstone
        let item = sample_imdb_movie("tt0111161", "Shawshank", 9.3);
        db.upsert_from_media_item(&item, WatchStatus::Completed)
            .unwrap();
        assert!(db.delete_entry("tt0111161", 0, "movie").unwrap());

        let tombstones = load_all_tombstones_on_conn(&db.conn).unwrap();
        assert_eq!(tombstones.len(), 1);
        assert_eq!(tombstones[0].imdb_id, "tt0111161");

        // Empty remote JSON merges cleanly into v2
        let (pulled_empty, deleted_empty, empty_merged) = db.merge_remote_sync("").unwrap();
        assert_eq!((pulled_empty, deleted_empty), (0, 0));
        let parsed_empty: ExportEnvelope = serde_json::from_str(&empty_merged).unwrap();
        assert_eq!(parsed_empty.version, 2);
        assert!(parsed_empty.items.is_empty());

        // Version 1 JSON envelope imports and merges cleanly into version 2
        let v1_json = r#"{
            "app": "CineVault",
            "version": 1,
            "exported_at": "2026-12-01T00:00:00Z",
            "count": 1,
            "items": [
                {
                    "imdb_id": "tt0468569",
                    "tmdb_id": 155,
                    "media_type": "movie",
                    "is_anime": false,
                    "title": "The Dark Knight",
                    "status": "Completed",
                    "personal_rating": 10,
                    "date_added": "2026-12-01T00:00:00Z",
                    "date_updated": "2026-12-01T00:00:00Z"
                }
            ]
        }"#;

        let (pulled_v1, deleted_v1, v2_out) = db.merge_remote_sync(v1_json).unwrap();
        assert_eq!((pulled_v1, deleted_v1), (1, 0));
        let parsed_v2: ExportEnvelope = serde_json::from_str(&v2_out).unwrap();
        assert_eq!(parsed_v2.version, 2);
        assert_eq!(parsed_v2.items.len(), 1);
        assert_eq!(parsed_v2.items[0].title, "The Dark Knight");

        let mut db_import_v1 = Database::open_in_memory().unwrap();
        let (imp_count, skip_count) = db_import_v1.import_json_str(v1_json).unwrap();
        assert_eq!((imp_count, skip_count), (1, 0));
    }

    #[test]
    fn watching_limit_of_20_redirects_new_and_switched_items_to_watch_later() {
        let mut db = Database::open_in_memory().unwrap();
        assert_eq!(crate::models::MAX_WATCHING_ITEMS, 20);

        // 1. Add 20 items to Watching
        for i in 1..=20 {
            let item = sample_imdb_movie(
                &format!("tt1000{i:03}"),
                &format!("Watching Title {i}"),
                8.0,
            );
            let saved = db
                .upsert_from_media_item(&item, WatchStatus::Watching)
                .unwrap();
            assert_eq!(saved.status, WatchStatus::Watching);
        }
        assert_eq!(db.count_watching_items().unwrap(), 20);

        // 2. Adding a 21st new item as Watching redirects to WatchLater
        let item_21 = sample_imdb_movie("tt1000021", "Watching Title 21", 8.1);
        let saved_21 = db
            .upsert_from_media_item(&item_21, WatchStatus::Watching)
            .unwrap();
        assert_eq!(saved_21.status, WatchStatus::WatchLater);
        assert_eq!(saved_21.paused_at_seconds, 0);
        assert_eq!(db.count_watching_items().unwrap(), 20);

        // Same via upsert_entry directly
        let mut entry_22 = sample_imdb_movie("tt1000022", "Watching Title 22", 7.9)
            .to_library_entry(WatchStatus::Watching);
        entry_22.paused_at_seconds = 320;
        let saved_22 = db.upsert_entry(&entry_22).unwrap();
        assert_eq!(saved_22.status, WatchStatus::WatchLater);
        assert_eq!(saved_22.paused_at_seconds, 0);
        assert_eq!(db.count_watching_items().unwrap(), 20);

        // 3. Switching an existing WatchLater / OnHold item to Watching redirects to WatchLater
        let on_hold_item = sample_imdb_movie("tt1000023", "On Hold Title", 7.5);
        db.upsert_from_media_item(&on_hold_item, WatchStatus::OnHold)
            .unwrap();
        let moved = db
            .update_status_by_identity("tt1000023", 0, "movie", WatchStatus::Watching)
            .unwrap()
            .expect("existing item should be returned");
        assert_eq!(moved.status, WatchStatus::WatchLater);
        assert_eq!(db.count_watching_items().unwrap(), 20);

        // 4. Updating an existing item that is already in Watching preserves Watching
        let mut existing_1 = db
            .get_by_identity("tt1000001", 0, "movie")
            .unwrap()
            .unwrap();
        existing_1.personal_rating = 9;
        existing_1.personal_notes = "Rewatching finale".to_string();
        existing_1.current_episode = 4;
        existing_1.paused_at_seconds = 745;
        let updated_1 = db.upsert_entry(&existing_1).unwrap();
        assert_eq!(updated_1.status, WatchStatus::Watching);
        assert_eq!(updated_1.personal_rating, 9);
        assert_eq!(updated_1.personal_notes, "Rewatching finale");
        assert_eq!(updated_1.current_episode, 4);
        assert_eq!(updated_1.paused_at_seconds, 745);
        assert_eq!(db.count_watching_items().unwrap(), 20);

        // 5. Importing JSON with Watching item when already at 20 redirects to WatchLater
        let import_json = r#"{
            "items": [
                {
                    "imdb_id": "tt1000024",
                    "tmdb_id": 0,
                    "media_type": "movie",
                    "is_anime": false,
                    "title": "Imported Overflow",
                    "status": "Watching",
                    "paused_at_seconds": 120
                }
            ]
        }"#;
        let (imported, skipped) = db.import_json_str(import_json).unwrap();
        assert_eq!((imported, skipped), (1, 0));
        let imported_entry = db
            .get_by_identity("tt1000024", 0, "movie")
            .unwrap()
            .unwrap();
        assert_eq!(imported_entry.status, WatchStatus::WatchLater);
        assert_eq!(imported_entry.paused_at_seconds, 0);
        assert_eq!(db.count_watching_items().unwrap(), 20);
    }

    #[test]
    fn watch_later_priority_persists_sorts_round_trips_and_resets_on_status_change() {
        let db = Database::open_in_memory().unwrap();

        let item_norm = sample_imdb_movie("tt2000001", "Normal Movie", 7.0);
        let item_med = sample_imdb_movie("tt2000002", "Medium Movie", 7.5);
        let item_high = sample_imdb_movie("tt2000003", "High Movie", 8.0);
        let item_first = sample_imdb_movie("tt2000004", "First Movie", 8.5);

        for item in [&item_norm, &item_med, &item_high, &item_first] {
            db.upsert_from_media_item(item, WatchStatus::WatchLater)
                .unwrap();
        }

        db.update_watch_priority_by_identity("tt2000002", 0, "movie", WatchPriority::Medium)
            .unwrap();
        db.update_watch_priority_by_identity("tt2000003", 0, "movie", WatchPriority::High)
            .unwrap();
        db.update_watch_priority_by_identity("tt2000004", 0, "movie", WatchPriority::WatchFirst)
            .unwrap();

        let sorted = db
            .list_entries(Some(WatchStatus::WatchLater), "", LibrarySort::Priority)
            .unwrap();
        let titles: Vec<&str> = sorted.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(
            titles,
            vec!["First Movie", "High Movie", "Medium Movie", "Normal Movie"]
        );

        // Status index reflects Watch Later priority
        let idx = db.status_index().unwrap();
        assert_eq!(idx.get_priority_for_item(&item_first), WatchPriority::WatchFirst);
        assert_eq!(idx.get_priority_for_item(&item_high), WatchPriority::High);
        assert_eq!(idx.get_priority_for_item(&item_med), WatchPriority::Medium);
        assert_eq!(idx.get_priority_for_item(&item_norm), WatchPriority::Normal);

        // Export & import JSON preserves watch_priority
        let (_, json_str) = db.export_v2_json_string().unwrap();
        let mut db_imported = Database::open_in_memory().unwrap();
        let (imp, skip) = db_imported.import_json_str(&json_str).unwrap();
        assert_eq!((imp, skip), (4, 0));
        let imported_first = db_imported
            .get_by_identity("tt2000004", 0, "movie")
            .unwrap()
            .unwrap();
        assert_eq!(imported_first.watch_priority, WatchPriority::WatchFirst.as_i32());

        // Moving from WatchLater -> Watching automatically resets watch_priority to 0
        let moved_watching = db
            .update_status_by_identity("tt2000004", 0, "movie", WatchStatus::Watching)
            .unwrap()
            .unwrap();
        assert_eq!(moved_watching.status, WatchStatus::Watching);
        assert_eq!(moved_watching.watch_priority, 0);

        // Moving from WatchLater -> Completed via upsert_entry resets watch_priority to 0
        let mut high_entry = db.get_by_identity("tt2000003", 0, "movie").unwrap().unwrap();
        assert_eq!(high_entry.watch_priority, WatchPriority::High.as_i32());
        high_entry.status = WatchStatus::Completed;
        let completed = db.upsert_entry(&high_entry).unwrap();
        assert_eq!(completed.status, WatchStatus::Completed);
        assert_eq!(completed.watch_priority, 0);
    }

    #[test]
    fn related_cache_uses_isolated_key_without_overwriting_discover_cache() {
        let tmp_path = std::env::temp_dir().join(format!(
            "cinevault_related_cache_test_{}.db",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&tmp_path);

        assert_eq!(related_cache_key(MediaGenre::SciFi), "related:sci-fi:v1");
        let discover_items = vec![sample_imdb_movie("tt0111161", "Discover Item", 9.0)];
        let related_items = vec![sample_imdb_movie("tt1160419", "Related Sci-Fi Item", 8.0)];

        save_discover_cache_at_path(
            &tmp_path,
            MediaCategory::All,
            MediaGenre::SciFi,
            1,
            &discover_items,
        )
        .unwrap();
        save_related_cache_at_path(&tmp_path, MediaGenre::SciFi, &related_items).unwrap();

        assert_eq!(
            load_discover_cache_at_path(&tmp_path, MediaCategory::All, MediaGenre::SciFi, 1)
                .unwrap(),
            Some(discover_items)
        );
        assert_eq!(
            load_related_cache_at_path(&tmp_path, MediaGenre::SciFi).unwrap(),
            Some(related_items)
        );
        assert_eq!(
            load_related_cache_at_path(&tmp_path, MediaGenre::Crime).unwrap(),
            None
        );

        let _ = std::fs::remove_file(&tmp_path);
    }
}
