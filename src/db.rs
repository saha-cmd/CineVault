use crate::models::{
    infer_data_source, parse_genres_value, LibraryEntry, LibrarySort, MediaCategory, MediaGenre,
    MediaItem, WatchStatus,
};
use chrono::{SecondsFormat, Utc};
use flate2::read::GzDecoder;
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;

const RATINGS_TTL_SECS: i64 = 7 * 24 * 60 * 60;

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
    status TEXT NOT NULL DEFAULT 'Plan to Watch',
    personal_rating INTEGER NOT NULL DEFAULT 0,
    personal_notes TEXT NOT NULL DEFAULT '',
    current_season INTEGER NOT NULL DEFAULT 1,
    current_episode INTEGER NOT NULL DEFAULT 0,
    paused_at_seconds INTEGER NOT NULL DEFAULT 0,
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
";

const SELECT_COLUMNS: &str = "
    id, tmdb_id, media_type, is_anime, title, original_title, tagline,
    overview, release_year, poster_path, backdrop_path, tmdb_rating,
    imdb_id, imdb_rating, genres,
    runtime, total_seasons, total_episodes, status, personal_rating,
    personal_notes, current_season, current_episode, date_added, date_updated,
    paused_at_seconds
";

#[derive(Debug, Default, Clone)]
pub struct LibraryStatusIndex {
    pub by_imdb: HashMap<String, WatchStatus>,
    pub by_tmdb: HashMap<(i64, String), WatchStatus>,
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

    pub fn is_completed(&self, item: &MediaItem) -> bool {
        self.get_for_item(item) == Some(WatchStatus::Completed)
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ExportEnvelope {
    pub app: String,
    pub version: u32,
    pub exported_at: String,
    pub count: usize,
    pub items: Vec<LibraryEntry>,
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
        let clamped_rating = entry.personal_rating.clamp(0, 10);
        let clamped_season = entry.current_season.max(1);
        let clamped_episode = clamp_episode(entry.current_episode, entry.total_episodes);
        let clamped_paused = if entry.status == WatchStatus::Completed {
            0
        } else {
            entry.paused_at_seconds.max(0)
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
                            paused_at_seconds = ?24
                        WHERE id = ?25",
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
                            entry.total_seasons,
                            entry.total_episodes,
                            entry.status.as_str(),
                            clamped_rating,
                            entry.personal_notes,
                            clamped_season,
                            clamped_episode,
                            date_updated,
                            clamped_paused,
                            row_id,
                        ],
                    )
                    .map_err(|e| format!("Failed to update library entry: {e}"))?;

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
                    current_episode, date_added, date_updated, paused_at_seconds
                ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6,
                    ?7, ?8, ?9, ?10, ?11,
                    ?12, ?13, ?14, ?15, ?16, ?17,
                    ?18, ?19, ?20, ?21,
                    ?22, ?23, ?24, ?25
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
                ],
            )
            .map_err(|e| format!("Failed to save library entry: {e}"))?;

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
    }

    pub fn update_status_by_identity(
        &self,
        imdb_id: &str,
        tmdb_id: i64,
        media_type: &str,
        status: WatchStatus,
    ) -> Result<bool, String> {
        let Some(existing) = self.get_by_identity(imdb_id, tmdb_id, media_type)? else {
            return Ok(false);
        };
        let Some(row_id) = existing.id else {
            return Ok(false);
        };
        let now = utc_now_iso();
        let affected = self
            .conn
            .execute(
                "UPDATE library SET
                    status = ?1,
                    paused_at_seconds = CASE WHEN ?1 = 'Completed' THEN 0 ELSE paused_at_seconds END,
                    date_updated = ?2
                 WHERE id = ?3",
                params![status.as_str(), now, row_id],
            )
            .map_err(|e| format!("Failed to update status: {e}"))?;
        Ok(affected > 0)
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
        let next_ep = clamp_episode(entry.current_episode.saturating_add(1), entry.total_episodes);
        let now = utc_now_iso();
        self.conn
            .execute(
                "UPDATE library SET
                    current_episode = ?1,
                    paused_at_seconds = CASE WHEN ?1 > current_episode THEN 0 ELSE paused_at_seconds END,
                    date_updated = ?2
                 WHERE id = ?3",
                params![next_ep, now, row_id],
            )
            .map_err(|e| format!("Failed to increment episode: {e}"))?;
        self.get_by_id(row_id)
    }

    #[allow(dead_code)]
    pub fn remove_entry(&self, tmdb_id: i64, media_type: &str) -> Result<bool, String> {
        self.remove_entry_by_identity("", tmdb_id, media_type)
    }

    pub fn remove_entry_by_identity(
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
            .prepare("SELECT imdb_id, tmdb_id, media_type, status FROM library")
            .map_err(|e| format!("Failed to query status index: {e}"))?;
        let rows = stmt
            .query_map([], |row| {
                let imdb_id: String = row.get(0)?;
                let tmdb_id: i64 = row.get(1)?;
                let media_type: String = row.get(2)?;
                let status_str: String = row.get(3)?;
                Ok((
                    imdb_id,
                    tmdb_id,
                    media_type,
                    WatchStatus::from_str_lossy(&status_str),
                ))
            })
            .map_err(|e| format!("Failed to map status rows: {e}"))?;

        let mut index = LibraryStatusIndex::default();
        for item in rows {
            let (imdb_id, tmdb_id, media_type, status) =
                item.map_err(|e| format!("Failed reading status row: {e}"))?;
            let imdb_trimmed = imdb_id.trim();
            if !imdb_trimmed.is_empty() {
                index.by_imdb.insert(imdb_trimmed.to_string(), status);
            }
            if tmdb_id > 0 {
                index.by_tmdb.insert((tmdb_id, media_type), status);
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

    pub fn export_json(&self, path: &Path) -> Result<usize, String> {
        let items = self.list_entries(None, "", LibrarySort::DateAdded)?;
        let count = items.len();
        let payload = ExportEnvelope {
            app: "CineVault".to_string(),
            version: 1,
            exported_at: utc_now_iso(),
            count,
            items,
        };
        let json = serde_json::to_string_pretty(&payload)
            .map_err(|e| format!("Failed to serialize library export: {e}"))?;
        fs::write(path, json).map_err(|e| format!("Failed to write export file: {e}"))?;
        Ok(count)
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
            let clamped_rating = entry.personal_rating.clamp(0, 10);
            let clamped_season = entry.current_season.max(1);
            let clamped_episode = clamp_episode(entry.current_episode, entry.total_episodes);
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
                        paused_at_seconds = ?24
                    WHERE id = ?25",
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
                        current_episode, date_added, date_updated, paused_at_seconds
                    ) VALUES (
                        ?1, ?2, ?3, ?4, ?5, ?6,
                        ?7, ?8, ?9, ?10, ?11,
                        ?12, ?13, ?14, ?15, ?16, ?17,
                        ?18, ?19, ?20, ?21,
                        ?22, ?23, ?24, ?25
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
                    ],
                )
                .map_err(|e| format!("Failed importing entry '{}': {e}", entry.title))?;
            }

            imported += 1;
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

/// Persist a successful Discover response for offline/slow-network fallback.
pub fn save_discover_cache_at_path(
    db_path: &Path,
    category: MediaCategory,
    genre: MediaGenre,
    page: u32,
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
    let key = discover_cache_key_for_genre(category, genre, page);
    save_discover_cache_on_conn(&conn, &key, items)
}

/// Load the last cached Discover items for `(category, genre, page)` if present.
pub fn load_discover_cache_at_path(
    db_path: &Path,
    category: MediaCategory,
    genre: MediaGenre,
    page: u32,
) -> Result<Option<Vec<MediaItem>>, String> {
    if !db_path.exists() {
        return Ok(None);
    }
    let conn = Connection::open(db_path)
        .map_err(|e| format!("Failed opening SQLite for discover cache read: {e}"))?;
    let _ = conn.busy_timeout(std::time::Duration::from_secs(3));
    let key = discover_cache_key_for_genre(category, genre, page);
    load_discover_cache_on_conn(&conn, &key)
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

    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_library_imdb_id ON library(imdb_id)",
        [],
    )
    .map_err(|e| format!("Failed creating idx_library_imdb_id: {e}"))?;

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
    if item.runtime > 0 {
        cur.runtime = item.runtime;
    }
    if item.total_seasons > 0 {
        cur.total_seasons = item.total_seasons;
    }
    if item.total_episodes > 0 {
        cur.total_episodes = item.total_episodes;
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
        status: WatchStatus::from_str_lossy(&status_str),
        personal_rating: row.get(19)?,
        personal_notes: row.get(20)?,
        current_season: row.get(21)?,
        current_episode: row.get(22)?,
        date_added: row.get(23)?,
        date_updated: row.get(24)?,
        paused_at_seconds: row.get::<_, i32>(25).unwrap_or(0).max(0),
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
    }

    #[test]
    fn json_export_import_round_trip_and_raw_array() {
        let db = Database::open_in_memory().unwrap();
        let item = sample_tv_item(555, 12);
        let mut entry = db
            .upsert_from_media_item(&item, WatchStatus::PlanToWatch)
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
        assert_eq!(parsed["version"], 1);
        assert_eq!(parsed["count"], 1);
        assert!(parsed["exported_at"].as_str().is_some());

        let mut db2 = Database::open_in_memory().unwrap();
        let (imported, skipped) = db2.import_json(&export_path).unwrap();
        assert_eq!(imported, 1);
        assert_eq!(skipped, 0);

        let loaded = db2.get_by_tmdb(555, "tv").unwrap().unwrap();
        assert_eq!(loaded.title, "Frieren: Beyond Journey's End");
        assert_eq!(loaded.personal_rating, 9);
        assert_eq!(loaded.current_episode, 5);
        assert!(loaded.is_anime);

        // Also test importing a raw JSON array directly (with integer is_anime)
        let raw_array = r#"[{
            "tmdb_id": 777,
            "media_type": "movie",
            "is_anime": 0,
            "title": "Inception",
            "status": "Completed",
            "personal_rating": 10
        }]"#;
        let (imp2, skip2) = db2.import_json_str(raw_array).unwrap();
        assert_eq!(imp2, 1);
        assert_eq!(skip2, 0);
        let m = db2.get_by_tmdb(777, "movie").unwrap().unwrap();
        assert_eq!(m.title, "Inception");
        assert_eq!(m.status, WatchStatus::Completed);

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
                status TEXT NOT NULL DEFAULT 'Plan to Watch',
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
            );",
        )
        .unwrap();

        run_migrations(&conn).unwrap();
        let db = Database { conn };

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
            .insert("tt0000002".to_string(), WatchStatus::PlanToWatch);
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
}
