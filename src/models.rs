use crate::google_drive::{DriveSyncSummary, GoogleDriveTokens};
use crate::updater::ReleaseInfo;
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Default)]
pub enum WatchStatus {
    #[serde(rename = "Watching")]
    Watching,
    #[serde(rename = "Completed")]
    Completed,
    #[serde(rename = "Watch Later")]
    #[default]
    WatchLater,
    #[serde(rename = "On Hold")]
    OnHold,
    #[serde(rename = "Dropped")]
    Dropped,
}

impl WatchStatus {
    pub const ALL: [WatchStatus; 5] = [
        WatchStatus::Watching,
        WatchStatus::Completed,
        WatchStatus::WatchLater,
        WatchStatus::OnHold,
        WatchStatus::Dropped,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            WatchStatus::Watching => "Watching",
            WatchStatus::Completed => "Completed",
            WatchStatus::WatchLater => "Watch Later",
            WatchStatus::OnHold => "On Hold",
            WatchStatus::Dropped => "Dropped",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        s.parse::<WatchStatus>().unwrap_or(WatchStatus::WatchLater)
    }
}

impl std::str::FromStr for WatchStatus {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "watching" => Ok(WatchStatus::Watching),
            "completed" => Ok(WatchStatus::Completed),
            "watch later" | "watchlater" | "plan to watch" | "plantowatch" => {
                Ok(WatchStatus::WatchLater)
            }
            "on hold" | "onhold" => Ok(WatchStatus::OnHold),
            "dropped" => Ok(WatchStatus::Dropped),
            _ => Err(format!("Unknown WatchStatus: '{s}'")),
        }
    }
}

impl<'de> Deserialize<'de> for WatchStatus {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let s = String::deserialize(deserializer)?;
        Ok(WatchStatus::from_str_lossy(&s))
    }
}

impl fmt::Display for WatchStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MediaCategory {
    #[default]
    All,
    Movies,
    WebSeries,
    Anime,
}

impl MediaCategory {
    #[allow(dead_code)]
    pub const ALL: [MediaCategory; 4] = [
        MediaCategory::All,
        MediaCategory::Movies,
        MediaCategory::WebSeries,
        MediaCategory::Anime,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            MediaCategory::All => "All",
            MediaCategory::Movies => "Movies",
            MediaCategory::WebSeries => "Web Series",
            MediaCategory::Anime => "Anime",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MediaGenre {
    #[default]
    All,
    Action,
    Adventure,
    Animation,
    Comedy,
    Crime,
    Drama,
    Fantasy,
    Horror,
    Mystery,
    Romance,
    SciFi,
    Thriller,
}

impl MediaGenre {
    pub const ALL: [MediaGenre; 13] = [
        MediaGenre::All,
        MediaGenre::Action,
        MediaGenre::Adventure,
        MediaGenre::Animation,
        MediaGenre::Comedy,
        MediaGenre::Crime,
        MediaGenre::Drama,
        MediaGenre::Fantasy,
        MediaGenre::Horror,
        MediaGenre::Mystery,
        MediaGenre::Romance,
        MediaGenre::SciFi,
        MediaGenre::Thriller,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MediaGenre::All => "All Genres",
            MediaGenre::Action => "Action",
            MediaGenre::Adventure => "Adventure",
            MediaGenre::Animation => "Animation",
            MediaGenre::Comedy => "Comedy",
            MediaGenre::Crime => "Crime",
            MediaGenre::Drama => "Drama",
            MediaGenre::Fantasy => "Fantasy",
            MediaGenre::Horror => "Horror",
            MediaGenre::Mystery => "Mystery",
            MediaGenre::Romance => "Romance",
            MediaGenre::SciFi => "Sci-Fi",
            MediaGenre::Thriller => "Thriller",
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            MediaGenre::All => "all",
            MediaGenre::Action => "action",
            MediaGenre::Adventure => "adventure",
            MediaGenre::Animation => "animation",
            MediaGenre::Comedy => "comedy",
            MediaGenre::Crime => "crime",
            MediaGenre::Drama => "drama",
            MediaGenre::Fantasy => "fantasy",
            MediaGenre::Horror => "horror",
            MediaGenre::Mystery => "mystery",
            MediaGenre::Romance => "romance",
            MediaGenre::SciFi => "sci-fi",
            MediaGenre::Thriller => "thriller",
        }
    }

    pub fn from_name(name: &str) -> Option<MediaGenre> {
        let norm = name.trim().to_ascii_lowercase();
        if norm.is_empty() {
            return None;
        }
        match norm.as_str() {
            "all" | "all genres" => Some(MediaGenre::All),
            "action" | "action & adventure" => Some(MediaGenre::Action),
            "adventure" => Some(MediaGenre::Adventure),
            "animation" | "anime" => Some(MediaGenre::Animation),
            "comedy" => Some(MediaGenre::Comedy),
            "crime" => Some(MediaGenre::Crime),
            "drama" => Some(MediaGenre::Drama),
            "fantasy" | "sci-fi & fantasy" => Some(MediaGenre::Fantasy),
            "horror" => Some(MediaGenre::Horror),
            "mystery" => Some(MediaGenre::Mystery),
            "romance" => Some(MediaGenre::Romance),
            "sci-fi" | "scifi" | "sci fi" | "science fiction" => Some(MediaGenre::SciFi),
            "thriller" | "suspense" => Some(MediaGenre::Thriller),
            _ => {
                if norm.contains("science fiction") || norm.contains("sci-fi") {
                    Some(MediaGenre::SciFi)
                } else if norm.contains("action") {
                    Some(MediaGenre::Action)
                } else if norm.contains("adventure") {
                    Some(MediaGenre::Adventure)
                } else if norm.contains("fantasy") {
                    Some(MediaGenre::Fantasy)
                } else {
                    None
                }
            }
        }
    }

    pub fn tmdb_movie_id(self) -> Option<i64> {
        match self {
            MediaGenre::All => None,
            MediaGenre::Action => Some(28),
            MediaGenre::Adventure => Some(12),
            MediaGenre::Animation => Some(16),
            MediaGenre::Comedy => Some(35),
            MediaGenre::Crime => Some(80),
            MediaGenre::Drama => Some(18),
            MediaGenre::Fantasy => Some(14),
            MediaGenre::Horror => Some(27),
            MediaGenre::Mystery => Some(9648),
            MediaGenre::Romance => Some(10749),
            MediaGenre::SciFi => Some(878),
            MediaGenre::Thriller => Some(53),
        }
    }

    pub fn tmdb_tv_id(self) -> Option<i64> {
        match self {
            MediaGenre::All => None,
            MediaGenre::Action => Some(10759),
            MediaGenre::Adventure => Some(10759),
            MediaGenre::Animation => Some(16),
            MediaGenre::Comedy => Some(35),
            MediaGenre::Crime => Some(80),
            MediaGenre::Drama => Some(18),
            MediaGenre::Fantasy => Some(10765),
            MediaGenre::Horror => Some(27),
            MediaGenre::Mystery => Some(9648),
            MediaGenre::Romance => Some(10749),
            MediaGenre::SciFi => Some(10765),
            MediaGenre::Thriller => Some(53),
        }
    }

    pub fn jikan_mal_id(self) -> Option<u32> {
        match self {
            MediaGenre::All => None,
            MediaGenre::Action => Some(1),
            MediaGenre::Adventure => Some(2),
            MediaGenre::Animation => None,
            MediaGenre::Comedy => Some(4),
            MediaGenre::Crime => None,
            MediaGenre::Drama => Some(8),
            MediaGenre::Fantasy => Some(10),
            MediaGenre::Horror => Some(14),
            MediaGenre::Mystery => Some(7),
            MediaGenre::Romance => Some(22),
            MediaGenre::SciFi => Some(24),
            MediaGenre::Thriller => Some(41),
        }
    }

    pub fn matches_item(self, item: &MediaItem) -> bool {
        if self == MediaGenre::All {
            return true;
        }
        if self == MediaGenre::Animation && item.is_anime {
            return true;
        }
        item.genres.iter().any(|g| {
            let low = g.trim().to_ascii_lowercase();
            match self {
                MediaGenre::All => true,
                MediaGenre::Action => low == "action" || low.contains("action"),
                MediaGenre::Adventure => low == "adventure" || low.contains("adventure"),
                MediaGenre::Animation => low == "animation" || low == "anime",
                MediaGenre::Comedy => low == "comedy",
                MediaGenre::Crime => low == "crime",
                MediaGenre::Drama => low == "drama",
                MediaGenre::Fantasy => low == "fantasy" || low.contains("fantasy"),
                MediaGenre::Horror => low == "horror",
                MediaGenre::Mystery => low == "mystery",
                MediaGenre::Romance => low == "romance",
                MediaGenre::SciFi => {
                    low == "sci-fi"
                        || low == "scifi"
                        || low == "science fiction"
                        || low.contains("sci-fi")
                        || low.contains("science fiction")
                }
                MediaGenre::Thriller => low == "thriller" || low == "suspense",
            }
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LibrarySort {
    #[default]
    DateAdded,
    ImdbRating,
    PersonalRating,
    Title,
}

impl LibrarySort {
    pub const ALL: [LibrarySort; 4] = [
        LibrarySort::DateAdded,
        LibrarySort::ImdbRating,
        LibrarySort::PersonalRating,
        LibrarySort::Title,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            LibrarySort::DateAdded => "Recently Added",
            LibrarySort::ImdbRating => "IMDb Rating",
            LibrarySort::PersonalRating => "Personal Rating",
            LibrarySort::Title => "Title (A-Z)",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CastMember {
    pub id: i64,
    pub name: String,
    #[serde(default)]
    pub character: String,
    #[serde(default)]
    pub profile_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WatchProvider {
    pub provider_id: i64,
    pub provider_name: String,
    #[serde(default)]
    pub logo_path: String,
    #[serde(default)]
    pub display_priority: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct WatchProvidersResult {
    #[serde(default)]
    pub region: String,
    #[serde(default)]
    pub link: String,
    #[serde(default)]
    pub flatrate: Vec<WatchProvider>,
    #[serde(default)]
    pub rent: Vec<WatchProvider>,
    #[serde(default)]
    pub buy: Vec<WatchProvider>,
}

impl WatchProvidersResult {
    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.flatrate.is_empty() && self.rent.is_empty() && self.buy.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MediaItem {
    #[serde(default)]
    pub imdb_id: String,
    #[serde(default)]
    pub tmdb_id: i64,
    #[serde(default)]
    pub media_type: String,
    #[serde(default)]
    pub is_anime: bool,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub original_title: String,
    #[serde(default)]
    pub tagline: String,
    #[serde(default)]
    pub overview: String,
    #[serde(default)]
    pub release_year: String,
    #[serde(default)]
    pub poster_path: String,
    #[serde(default)]
    pub backdrop_path: String,
    #[serde(default)]
    pub imdb_rating: f64,
    #[serde(default)]
    pub tmdb_rating: f64,
    #[serde(default)]
    pub data_source: String,
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default)]
    pub runtime: i32,
    #[serde(default)]
    pub total_seasons: i32,
    #[serde(default)]
    pub total_episodes: i32,
    #[serde(default)]
    pub cast: Vec<CastMember>,
    #[serde(default)]
    pub trailer_url: Option<String>,
    #[serde(default)]
    pub watch_providers: Option<WatchProvidersResult>,
    #[serde(default)]
    pub rotten_tomatoes: Option<String>,
    #[serde(default)]
    pub metacritic_score: Option<String>,
}

impl MediaItem {
    pub fn badge_category(&self) -> MediaCategory {
        if self.is_anime {
            MediaCategory::Anime
        } else if self.media_type == "tv" {
            MediaCategory::WebSeries
        } else {
            MediaCategory::Movies
        }
    }

    pub fn is_episodic(&self) -> bool {
        self.media_type == "tv"
            || self.is_anime
            || self.total_seasons > 0
            || self.total_episodes > 0
    }

    /// Canonical identifier used to match items across Discover, Search, and Library.
    pub fn unique_key(&self) -> String {
        if self.imdb_id.trim().is_empty() && self.tmdb_id <= 0 {
            format!("title:{}:{}:{}", self.media_type, self.title, self.release_year)
        } else {
            canonical_media_key(&self.imdb_id, self.tmdb_id, &self.media_type)
        }
    }

    /// Primary rating badge `(source_label, score)`, preferring official IMDb rating.
    pub fn primary_rating(&self) -> Option<(&'static str, f64)> {
        select_primary_rating(self.imdb_rating, self.tmdb_rating)
    }

    pub fn to_library_entry(&self, status: WatchStatus) -> LibraryEntry {
        LibraryEntry {
            id: None,
            imdb_id: self.imdb_id.clone(),
            tmdb_id: self.tmdb_id,
            media_type: self.media_type.clone(),
            is_anime: self.is_anime,
            title: self.title.clone(),
            original_title: self.original_title.clone(),
            tagline: self.tagline.clone(),
            overview: self.overview.clone(),
            release_year: self.release_year.clone(),
            poster_path: self.poster_path.clone(),
            backdrop_path: self.backdrop_path.clone(),
            imdb_rating: self.imdb_rating,
            tmdb_rating: self.tmdb_rating,
            data_source: if self.data_source.is_empty() {
                infer_data_source(&self.imdb_id, self.tmdb_id)
            } else {
                self.data_source.clone()
            },
            genres: self.genres.clone(),
            runtime: self.runtime,
            total_seasons: self.total_seasons,
            total_episodes: self.total_episodes,
            status,
            personal_rating: 0,
            personal_notes: String::new(),
            current_season: 1,
            current_episode: 0,
            paused_at_seconds: 0,
            date_added: String::new(),
            date_updated: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LibraryEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<i64>,
    #[serde(default)]
    pub imdb_id: String,
    #[serde(default)]
    pub tmdb_id: i64,
    pub media_type: String,
    #[serde(default, deserialize_with = "deserialize_bool_or_int")]
    pub is_anime: bool,
    pub title: String,
    #[serde(default)]
    pub original_title: String,
    #[serde(default)]
    pub tagline: String,
    #[serde(default)]
    pub overview: String,
    #[serde(default)]
    pub release_year: String,
    #[serde(default)]
    pub poster_path: String,
    #[serde(default)]
    pub backdrop_path: String,
    #[serde(default)]
    pub imdb_rating: f64,
    #[serde(default)]
    pub tmdb_rating: f64,
    #[serde(default)]
    pub data_source: String,
    #[serde(default, deserialize_with = "deserialize_genres_flexible")]
    pub genres: Vec<String>,
    #[serde(default)]
    pub runtime: i32,
    #[serde(default)]
    pub total_seasons: i32,
    #[serde(default)]
    pub total_episodes: i32,
    #[serde(default, deserialize_with = "deserialize_status_lossy")]
    pub status: WatchStatus,
    #[serde(default)]
    pub personal_rating: i32,
    #[serde(default)]
    pub personal_notes: String,
    #[serde(default = "default_season")]
    pub current_season: i32,
    #[serde(default)]
    pub current_episode: i32,
    #[serde(default)]
    pub paused_at_seconds: i32,
    #[serde(default)]
    pub date_added: String,
    #[serde(default)]
    pub date_updated: String,
}

fn default_season() -> i32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeletedLibraryItem {
    #[serde(default)]
    pub imdb_id: String,
    #[serde(default)]
    pub tmdb_id: i64,
    pub media_type: String,
    pub deleted_at: String,
}

/// Formats non-negative seconds as `HH:MM:SS` (`>= 3600s`) or `MM:SS` (`< 3600s`).
pub fn format_timestamp(total_seconds: i32) -> String {
    let secs = total_seconds.max(0);
    if secs >= 3600 {
        let h = secs / 3600;
        let m = (secs % 3600) / 60;
        let s = secs % 60;
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        let m = secs / 60;
        let s = secs % 60;
        format!("{m:02}:{s:02}")
    }
}

/// Safely parses `"HH:MM:SS"`, `"MM:SS"`, `"<N>s"`, `"<N>m"`, or plain integer minutes into seconds.
pub fn parse_timestamp(input: &str) -> Option<i32> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }

    if let Some(secs_str) = trimmed.strip_suffix('s').or_else(|| trimmed.strip_suffix('S')) {
        let s: i32 = secs_str.trim().parse().ok()?;
        return (s >= 0).then_some(s);
    }

    if let Some(mins_str) = trimmed.strip_suffix('m').or_else(|| trimmed.strip_suffix('M')) {
        let m: i32 = mins_str.trim().parse().ok()?;
        return (m >= 0).then(|| m.saturating_mul(60));
    }

    if trimmed.contains(':') {
        let parts: Vec<&str> = trimmed.split(':').collect();
        return match parts.as_slice() {
            [mm_str, ss_str] => {
                let mm: i32 = mm_str.trim().parse().ok()?;
                let ss: i32 = ss_str.trim().parse().ok()?;
                if mm < 0 || !(0..60).contains(&ss) {
                    return None;
                }
                mm.checked_mul(60)?.checked_add(ss)
            }
            [hh_str, mm_str, ss_str] => {
                let hh: i32 = hh_str.trim().parse().ok()?;
                let mm: i32 = mm_str.trim().parse().ok()?;
                let ss: i32 = ss_str.trim().parse().ok()?;
                if hh < 0 || !(0..60).contains(&mm) || !(0..60).contains(&ss) {
                    return None;
                }
                hh.checked_mul(3600)?
                    .checked_add(mm.checked_mul(60)?)?
                    .checked_add(ss)
            }
            _ => None,
        };
    }

    // Plain integer interpreted as minutes (e.g. "45" -> 2700s)
    let mins: i32 = trimmed.parse().ok()?;
    (mins >= 0).then(|| mins.saturating_mul(60))
}

impl LibraryEntry {
    pub fn badge_category(&self) -> MediaCategory {
        if self.is_anime {
            MediaCategory::Anime
        } else if self.media_type == "tv" {
            MediaCategory::WebSeries
        } else {
            MediaCategory::Movies
        }
    }

    pub fn is_episodic(&self) -> bool {
        self.media_type == "tv"
            || self.is_anime
            || self.total_seasons > 0
            || self.total_episodes > 0
    }

    pub fn unique_key(&self) -> String {
        canonical_media_key(&self.imdb_id, self.tmdb_id, &self.media_type)
    }

    pub fn primary_rating(&self) -> Option<(&'static str, f64)> {
        select_primary_rating(self.imdb_rating, self.tmdb_rating)
    }

    pub fn to_media_item(&self) -> MediaItem {
        MediaItem {
            imdb_id: self.imdb_id.clone(),
            tmdb_id: self.tmdb_id,
            media_type: self.media_type.clone(),
            is_anime: self.is_anime,
            title: self.title.clone(),
            original_title: self.original_title.clone(),
            tagline: self.tagline.clone(),
            overview: self.overview.clone(),
            release_year: self.release_year.clone(),
            poster_path: self.poster_path.clone(),
            backdrop_path: self.backdrop_path.clone(),
            imdb_rating: self.imdb_rating,
            tmdb_rating: self.tmdb_rating,
            data_source: if self.data_source.is_empty() {
                infer_data_source(&self.imdb_id, self.tmdb_id)
            } else {
                self.data_source.clone()
            },
            genres: self.genres.clone(),
            runtime: self.runtime,
            total_seasons: self.total_seasons,
            total_episodes: self.total_episodes,
            cast: Vec::new(),
            trailer_url: None,
            watch_providers: None,
            rotten_tomatoes: None,
            metacritic_score: None,
        }
    }
}

pub fn canonical_media_key(imdb_id: &str, tmdb_id: i64, media_type: &str) -> String {
    let trimmed_imdb = imdb_id.trim();
    if !trimmed_imdb.is_empty() {
        format!("imdb:{trimmed_imdb}")
    } else {
        format!("tmdb:{media_type}:{tmdb_id}")
    }
}

pub fn select_primary_rating(imdb_rating: f64, tmdb_rating: f64) -> Option<(&'static str, f64)> {
    if imdb_rating > 0.0 {
        Some(("IMDb", imdb_rating))
    } else if tmdb_rating > 0.0 {
        Some(("TMDB (Fallback)", tmdb_rating))
    } else {
        None
    }
}

pub fn infer_data_source(imdb_id: &str, tmdb_id: i64) -> String {
    if !imdb_id.trim().is_empty() || tmdb_id <= 0 {
        "IMDb".to_string()
    } else {
        "TMDB Fallback".to_string()
    }
}

fn deserialize_bool_or_int<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum BoolOrInt {
        Bool(bool),
        Int(i64),
    }

    match BoolOrInt::deserialize(deserializer)? {
        BoolOrInt::Bool(b) => Ok(b),
        BoolOrInt::Int(n) => Ok(n != 0),
    }
}

fn deserialize_status_lossy<'de, D>(deserializer: D) -> Result<WatchStatus, D::Error>
where
    D: Deserializer<'de>,
{
    let s = String::deserialize(deserializer)?;
    Ok(WatchStatus::from_str_lossy(&s))
}

fn deserialize_genres_flexible<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let val = serde_json::Value::deserialize(deserializer)?;
    Ok(parse_genres_value(&val))
}

pub fn parse_genres_value(val: &serde_json::Value) -> Vec<String> {
    match val {
        serde_json::Value::Array(arr) => arr
            .iter()
            .filter_map(|item| match item {
                serde_json::Value::String(s) => Some(s.trim().to_string()),
                serde_json::Value::Object(map) => map
                    .get("name")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string()),
                _ => None,
            })
            .filter(|s| !s.is_empty())
            .collect(),
        serde_json::Value::String(s) => {
            if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(s) {
                parse_genres_value(&parsed)
            } else {
                Vec::new()
            }
        }
        _ => Vec::new(),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaginatedResults {
    pub items: Vec<MediaItem>,
    pub page: u32,
    pub total_pages: u32,
}

#[derive(Debug, Clone)]
pub struct DecodedImage {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

#[derive(Debug)]
pub enum AppEvent {
    DiscoverLoaded {
        req_id: u64,
        append: bool,
        result: Result<PaginatedResults, String>,
    },
    SearchLoaded {
        req_id: u64,
        append: bool,
        result: Result<PaginatedResults, String>,
    },
    AutocompleteLoaded {
        req_id: u64,
        query: String,
        result: Result<Vec<MediaItem>, String>,
    },
    DetailsLoaded {
        req_id: u64,
        is_final: bool,
        result: Result<MediaItem, String>,
    },
    SpotlightEnriched {
        item: MediaItem,
    },
    ImageReady {
        cache_key: String,
        result: Result<DecodedImage, String>,
    },
    ImdbRatingsSynced {
        result: Result<usize, String>,
    },
    UpdateCheckFinished {
        silent: bool,
        result: Result<Option<ReleaseInfo>, String>,
    },
    UpdateDownloadProgress {
        downloaded_bytes: u64,
        total_bytes: u64,
    },
    UpdateDownloadFinished {
        result: Result<(ReleaseInfo, PathBuf), String>,
    },
    GoogleDriveConnected {
        result: Result<GoogleDriveTokens, String>,
    },
    GoogleDriveSynced {
        manual: bool,
        result: Result<DriveSyncSummary, String>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_and_parse_timestamp_handle_hhmmss_mmss_and_units() {
        assert_eq!(format_timestamp(-10), "00:00");
        assert_eq!(format_timestamp(0), "00:00");
        assert_eq!(format_timestamp(872), "14:32");
        assert_eq!(format_timestamp(4465), "01:14:25");

        assert_eq!(parse_timestamp("1:14:25"), Some(4465));
        assert_eq!(parse_timestamp("01:14:25"), Some(4465));
        assert_eq!(parse_timestamp("14:32"), Some(872));
        assert_eq!(parse_timestamp("45"), Some(2700));
        assert_eq!(parse_timestamp("45s"), Some(45));
        assert_eq!(parse_timestamp("12m"), Some(720));

        assert_eq!(parse_timestamp(""), None);
        assert_eq!(parse_timestamp("-5"), None);
        assert_eq!(parse_timestamp("12:75"), None);
        assert_eq!(parse_timestamp("1:2:3:4"), None);
        assert_eq!(parse_timestamp("not-a-time"), None);
    }

    fn dummy_item_with_genres(genres: &[&str], is_anime: bool) -> MediaItem {
        MediaItem {
            imdb_id: "tt1234567".to_string(),
            tmdb_id: 0,
            media_type: if is_anime { "tv" } else { "movie" }.to_string(),
            is_anime,
            title: "Sample".to_string(),
            original_title: String::new(),
            tagline: String::new(),
            overview: String::new(),
            release_year: "2024".to_string(),
            poster_path: String::new(),
            backdrop_path: String::new(),
            imdb_rating: 8.0,
            tmdb_rating: 0.0,
            data_source: "IMDb".to_string(),
            genres: genres.iter().map(|s| s.to_string()).collect(),
            runtime: 0,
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
    fn media_genre_from_name_and_matches_item_handle_aliases() {
        assert_eq!(MediaGenre::ALL.len(), 13);
        assert_eq!(MediaGenre::ALL[0], MediaGenre::All);

        assert_eq!(MediaGenre::from_name("Science Fiction"), Some(MediaGenre::SciFi));
        assert_eq!(MediaGenre::from_name("sci-fi"), Some(MediaGenre::SciFi));
        assert_eq!(
            MediaGenre::from_name("Action & Adventure"),
            Some(MediaGenre::Action)
        );
        assert_eq!(
            MediaGenre::from_name("Sci-Fi & Fantasy"),
            Some(MediaGenre::Fantasy)
        );
        assert_eq!(MediaGenre::from_name("unknown-tag"), None);

        let scifi_movie = dummy_item_with_genres(&["Science Fiction", "Drama"], false);
        assert!(MediaGenre::All.matches_item(&scifi_movie));
        assert!(MediaGenre::SciFi.matches_item(&scifi_movie));
        assert!(MediaGenre::Drama.matches_item(&scifi_movie));
        assert!(!MediaGenre::Horror.matches_item(&scifi_movie));

        let tv_hybrid = dummy_item_with_genres(&["Action & Adventure", "Sci-Fi & Fantasy"], false);
        assert!(MediaGenre::Action.matches_item(&tv_hybrid));
        assert!(MediaGenre::Adventure.matches_item(&tv_hybrid));
        assert!(MediaGenre::Fantasy.matches_item(&tv_hybrid));
        assert!(MediaGenre::SciFi.matches_item(&tv_hybrid));
        assert!(!MediaGenre::Comedy.matches_item(&tv_hybrid));

        let anime_item = dummy_item_with_genres(&["Fantasy"], true);
        assert!(MediaGenre::Animation.matches_item(&anime_item));
        assert!(MediaGenre::Fantasy.matches_item(&anime_item));
        assert!(!MediaGenre::Horror.matches_item(&anime_item));
    }

    #[test]
    fn watch_status_maps_legacy_plan_to_watch_to_watch_later() {
        assert_eq!(WatchStatus::ALL.len(), 5);
        assert_eq!(WatchStatus::default(), WatchStatus::WatchLater);

        assert_eq!("Plan to Watch".parse::<WatchStatus>(), Ok(WatchStatus::WatchLater));
        assert_eq!("plan to watch".parse::<WatchStatus>(), Ok(WatchStatus::WatchLater));
        assert_eq!("plantowatch".parse::<WatchStatus>(), Ok(WatchStatus::WatchLater));
        assert_eq!(
            WatchStatus::from_str_lossy("Plan to Watch"),
            WatchStatus::WatchLater
        );

        let parsed: WatchStatus = serde_json::from_str("\"Plan to Watch\"").unwrap();
        assert_eq!(parsed, WatchStatus::WatchLater);
    }
}
