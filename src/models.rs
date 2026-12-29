use crate::google_drive::{DriveSyncSummary, GoogleDriveTokens};
use crate::updater::{PendingWhatsNew, ReleaseInfo};
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;
use std::path::PathBuf;

pub const MAX_WATCHING_ITEMS: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WatchPriority {
    #[default]
    Normal = 0,
    WatchFirst = 1,
    High = 2,
    Medium = 3,
}

impl WatchPriority {
    pub const ALL: [WatchPriority; 4] = [
        WatchPriority::WatchFirst,
        WatchPriority::High,
        WatchPriority::Medium,
        WatchPriority::Normal,
    ];

    pub fn as_i32(self) -> i32 {
        self as i32
    }

    pub fn from_i32(v: i32) -> Self {
        match v {
            1 => WatchPriority::WatchFirst,
            2 => WatchPriority::High,
            3 => WatchPriority::Medium,
            _ => WatchPriority::Normal,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            WatchPriority::WatchFirst => "Watch First",
            WatchPriority::High => "High",
            WatchPriority::Medium => "Medium",
            WatchPriority::Normal => "Normal",
        }
    }

    #[allow(dead_code)]
    pub fn badge_label(self) -> Option<&'static str> {
        match self {
            WatchPriority::WatchFirst => Some("★ WATCH FIRST"),
            WatchPriority::High => Some("▲ HIGH"),
            WatchPriority::Medium => Some("● MED"),
            WatchPriority::Normal => None,
        }
    }

    pub fn sort_rank(self) -> u8 {
        match self {
            WatchPriority::WatchFirst => 0,
            WatchPriority::High => 1,
            WatchPriority::Medium => 2,
            WatchPriority::Normal => 3,
        }
    }
}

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

    pub fn dot_color(self) -> egui::Color32 {
        match self {
            WatchStatus::Watching => egui::Color32::from_rgb(0x34, 0xD3, 0x99),
            WatchStatus::Completed => egui::Color32::from_rgb(0x38, 0xBD, 0xF8),
            WatchStatus::WatchLater => egui::Color32::from_rgb(0x81, 0x8C, 0xF8),
            WatchStatus::OnHold => egui::Color32::from_rgb(0xFB, 0xBF, 0x24),
            WatchStatus::Dropped => egui::Color32::from_rgb(0xFB, 0x71, 0x85),
        }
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
    Priority,
    ImdbRating,
    PersonalRating,
    Title,
}

impl LibrarySort {
    pub const ALL: [LibrarySort; 5] = [
        LibrarySort::DateAdded,
        LibrarySort::Priority,
        LibrarySort::ImdbRating,
        LibrarySort::PersonalRating,
        LibrarySort::Title,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            LibrarySort::DateAdded => "Recently Added",
            LibrarySort::Priority => "Watch Priority",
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
    pub season_episode_counts: Vec<i32>,
    #[serde(default)]
    pub season_episode_runtimes: Vec<Vec<i32>>,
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
            || !self.season_episode_counts.is_empty()
            || !self.season_episode_runtimes.is_empty()
    }

    pub fn effective_total_seasons(&self) -> i32 {
        effective_total_seasons_impl(&self.season_episode_counts, self.total_seasons)
    }

    pub fn max_episodes_for_season(&self, season: i32) -> i32 {
        max_episodes_for_season_impl(
            &self.season_episode_counts,
            self.total_seasons,
            self.total_episodes,
            season,
        )
    }

    #[allow(dead_code)]
    pub fn episode_duration_seconds(&self, season: i32, episode: i32) -> i32 {
        episode_duration_seconds_impl(&self.season_episode_runtimes, self.runtime, season, episode)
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
            season_episode_counts: self.season_episode_counts.clone(),
            season_episode_runtimes: self.season_episode_runtimes.clone(),
            status,
            personal_rating: 0,
            personal_notes: String::new(),
            current_season: 1,
            current_episode: 0,
            paused_at_seconds: 0,
            watch_priority: 0,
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
    #[serde(default)]
    pub season_episode_counts: Vec<i32>,
    #[serde(default)]
    pub season_episode_runtimes: Vec<Vec<i32>>,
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
    pub watch_priority: i32,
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
            || !self.season_episode_counts.is_empty()
            || !self.season_episode_runtimes.is_empty()
    }

    pub fn effective_total_seasons(&self) -> i32 {
        effective_total_seasons_impl(&self.season_episode_counts, self.total_seasons)
    }

    pub fn max_episodes_for_season(&self, season: i32) -> i32 {
        max_episodes_for_season_impl(
            &self.season_episode_counts,
            self.total_seasons,
            self.total_episodes,
            season,
        )
    }

    #[allow(dead_code)]
    pub fn episode_duration_seconds(&self, season: i32, episode: i32) -> i32 {
        episode_duration_seconds_impl(&self.season_episode_runtimes, self.runtime, season, episode)
    }

    pub fn unique_key(&self) -> String {
        canonical_media_key(&self.imdb_id, self.tmdb_id, &self.media_type)
    }

    #[allow(dead_code)]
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
            season_episode_counts: self.season_episode_counts.clone(),
            season_episode_runtimes: self.season_episode_runtimes.clone(),
            cast: Vec::new(),
            trailer_url: None,
            watch_providers: None,
            rotten_tomatoes: None,
            metacritic_score: None,
        }
    }
}

fn effective_total_seasons_impl(season_episode_counts: &[i32], fallback_total_seasons: i32) -> i32 {
    if !season_episode_counts.is_empty() {
        season_episode_counts.len() as i32
    } else {
        fallback_total_seasons.max(0)
    }
}

fn episode_duration_seconds_impl(
    season_episode_runtimes: &[Vec<i32>],
    fallback_runtime_mins: i32,
    season: i32,
    episode: i32,
) -> i32 {
    if season >= 1 && (season as usize) <= season_episode_runtimes.len() {
        let season_eps = &season_episode_runtimes[(season - 1) as usize];
        let ep_idx = (episode.max(1) - 1) as usize;
        if ep_idx < season_eps.len() && season_eps[ep_idx] > 0 {
            return season_eps[ep_idx];
        }
        let mut sum: i64 = 0;
        let mut count: i64 = 0;
        for &secs in season_eps {
            if secs > 0 {
                sum += secs as i64;
                count += 1;
            }
        }
        if count > 0 {
            return (sum / count) as i32;
        }
    }
    if fallback_runtime_mins > 0 {
        fallback_runtime_mins * 60
    } else {
        0
    }
}

fn max_episodes_for_season_impl(
    season_episode_counts: &[i32],
    fallback_total_seasons: i32,
    fallback_total_episodes: i32,
    season: i32,
) -> i32 {
    if season >= 1 && (season as usize) <= season_episode_counts.len() {
        season_episode_counts[(season - 1) as usize].max(0)
    } else if effective_total_seasons_impl(season_episode_counts, fallback_total_seasons) <= 1
        && fallback_total_episodes > 0
    {
        fallback_total_episodes
    } else {
        0
    }
}

/// Strictly clamps `(season, episode)` against per-season episode counts when available,
/// falling back to `fallback_total_seasons` / `fallback_total_episodes` when counts are absent.
pub fn clamp_season_and_episode(
    season: i32,
    episode: i32,
    season_episode_counts: &[i32],
    fallback_total_seasons: i32,
    fallback_total_episodes: i32,
) -> (i32, i32) {
    let max_s = if !season_episode_counts.is_empty() {
        season_episode_counts.len() as i32
    } else if fallback_total_seasons > 0 {
        fallback_total_seasons
    } else {
        999
    };
    let clamped_s = season.clamp(1, max_s.max(1));
    let max_ep = if (clamped_s as usize) <= season_episode_counts.len() {
        season_episode_counts[(clamped_s - 1) as usize].max(0)
    } else if max_s == 1 && fallback_total_episodes > 0 {
        fallback_total_episodes
    } else if season_episode_counts.is_empty()
        && fallback_total_seasons <= 0
        && fallback_total_episodes > 0
    {
        fallback_total_episodes
    } else {
        0
    };
    let clamped_ep = if max_ep > 0 {
        episode.clamp(0, max_ep)
    } else {
        episode.max(0)
    };
    (clamped_s, clamped_ep)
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

#[derive(Debug, Clone, PartialEq)]
pub struct RecommendationShelf {
    pub shelf_key: String, // e.g., "cat:movies", "cat:web_series", "cat:anime", or "hero:<key>"
    pub category: MediaCategory,
    pub anchor_keys: Vec<String>,
    pub anchor_titles: Vec<String>,
    pub genre: Option<MediaGenre>, // Some(g) if all resolved anchors share one primary genre; None if mixed / All
    pub heading: String,
    pub items: Vec<MediaItem>,
}

pub fn format_recommendation_heading(genre: MediaGenre, anchor_title: &str) -> String {
    format!("More {} Like {}", genre.label(), anchor_title.trim())
}

pub fn format_group_recommendation_heading(titles: &[String]) -> String {
    match titles.len() {
        0 => "Recommended For You".to_string(),
        1 => format!("Because You're Watching {}", titles[0].trim()),
        2 => format!(
            "Because You're Watching {} & {}",
            titles[0].trim(),
            titles[1].trim()
        ),
        3 => format!(
            "Because You're Watching {}, {} & {}",
            titles[0].trim(),
            titles[1].trim(),
            titles[2].trim()
        ),
        n => format!(
            "Because You're Watching {}, {}, {} & {} more",
            titles[0].trim(),
            titles[1].trim(),
            titles[2].trim(),
            n - 3
        ),
    }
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
    HeroBackdropResolved {
        identity_key: String,
        url: Option<String>,
    },
    AnchorAnimeDetected {
        imdb_id: String,
        tmdb_id: i64,
        media_type: String,
        is_anime: bool,
    },
    RecommendationsLoaded {
        signature: String,
        shelves: Vec<RecommendationShelf>,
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
    UpdateDownloadCancelled,
    WhatsNewNotesLoaded(Option<PendingWhatsNew>),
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

        assert_eq!(
            format_recommendation_heading(MediaGenre::SciFi, "Dune"),
            "More Sci-Fi Like Dune"
        );
        assert_eq!(
            format_recommendation_heading(MediaGenre::Crime, "The Mentalist"),
            "More Crime Like The Mentalist"
        );
        assert_eq!(
            format_group_recommendation_heading(&["Dune: Part Two".to_string()]),
            "Because You're Watching Dune: Part Two"
        );
        assert_eq!(
            format_group_recommendation_heading(&["X".to_string(), "Y".to_string()]),
            "Because You're Watching X & Y"
        );
        assert_eq!(
            format_group_recommendation_heading(&[
                "X".to_string(),
                "Y".to_string(),
                "Z".to_string()
            ]),
            "Because You're Watching X, Y & Z"
        );
        assert_eq!(
            format_group_recommendation_heading(&[
                "X".to_string(),
                "Y".to_string(),
                "Z".to_string(),
                "W".to_string(),
                "V".to_string(),
            ]),
            "Because You're Watching X, Y, Z & 2 more"
        );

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

    #[test]
    fn clamp_season_and_episode_enforces_per_season_limits_and_switching() {
        let counts = vec![24, 12, 8];

        // Caps season to 1..=counts.len() and episode to counts[season - 1]
        assert_eq!(clamp_season_and_episode(0, 5, &counts, 3, 44), (1, 5));
        assert_eq!(clamp_season_and_episode(5, 99, &counts, 3, 44), (3, 8));
        assert_eq!(clamp_season_and_episode(1, 30, &counts, 3, 44), (1, 24));
        assert_eq!(clamp_season_and_episode(2, 15, &counts, 3, 44), (2, 12));

        // Switching from a longer season (S1 Ep 24) to a shorter season (S3, max 8) clamps Ep downward
        assert_eq!(clamp_season_and_episode(3, 24, &counts, 3, 44), (3, 8));

        // Single-season fallback uses fallback_total_episodes
        assert_eq!(clamp_season_and_episode(2, 20, &[], 1, 13), (1, 13));

        // Unknown multi-season breakdown does not apply total_episodes as per-season cap
        assert_eq!(clamp_season_and_episode(2, 10, &[], 3, 30), (2, 10));

        let mut item = dummy_item_with_genres(&["Action"], true);
        item.season_episode_counts = counts.clone();
        item.total_seasons = 3;
        item.total_episodes = 44;
        assert_eq!(item.effective_total_seasons(), 3);
        assert_eq!(item.max_episodes_for_season(1), 24);
        assert_eq!(item.max_episodes_for_season(2), 12);
        assert_eq!(item.max_episodes_for_season(3), 8);
        assert_eq!(item.max_episodes_for_season(4), 0);

        let entry = item.to_library_entry(WatchStatus::Watching);
        assert_eq!(entry.effective_total_seasons(), 3);
        assert_eq!(entry.max_episodes_for_season(2), 12);
        assert_eq!(entry.to_media_item().season_episode_counts, counts);
    }

    #[test]
    fn episode_duration_seconds_returns_exact_per_episode_runtime_and_no_fake_1h() {
        let mut item = dummy_item_with_genres(&["Drama"], false);
        item.media_type = "tv".to_string();
        item.runtime = 60; // Coarse series average must be overridden by exact episode runtimes
        item.season_episode_counts = vec![3, 2];
        item.season_episode_runtimes = vec![vec![2820, 3180, 0], vec![4680, 2940]];

        // Ep 0 previews Episode 1; Ep 1, 2 return exact seconds; Ep 3 averages positive S1 durations
        assert_eq!(item.episode_duration_seconds(1, 0), 2820);
        assert_eq!(item.episode_duration_seconds(1, 1), 2820);
        assert_eq!(item.episode_duration_seconds(1, 2), 3180);
        assert_eq!(item.episode_duration_seconds(1, 3), 3000);
        assert_eq!(item.episode_duration_seconds(2, 1), 4680);
        assert_eq!(item.episode_duration_seconds(2, 2), 2940);

        let entry = item.to_library_entry(WatchStatus::Watching);
        assert_eq!(entry.episode_duration_seconds(1, 2), 3180);
        assert_eq!(entry.episode_duration_seconds(2, 1), 4680);
        assert_eq!(entry.to_media_item().season_episode_runtimes, item.season_episode_runtimes);

        // When both season_episode_runtimes is empty and runtime == 0, returns 0 (never 3600s)
        let mut unknown = dummy_item_with_genres(&["Drama"], false);
        unknown.media_type = "tv".to_string();
        unknown.runtime = 0;
        assert_eq!(unknown.episode_duration_seconds(1, 1), 0);
    }

    #[test]
    fn watch_priority_mapping_labels_and_sort_rank() {
        assert_eq!(WatchPriority::from_i32(1), WatchPriority::WatchFirst);
        assert_eq!(WatchPriority::from_i32(2), WatchPriority::High);
        assert_eq!(WatchPriority::from_i32(3), WatchPriority::Medium);
        assert_eq!(WatchPriority::from_i32(0), WatchPriority::Normal);
        assert_eq!(WatchPriority::from_i32(99), WatchPriority::Normal);

        assert_eq!(WatchPriority::WatchFirst.label(), "Watch First");
        assert_eq!(WatchPriority::High.label(), "High");
        assert_eq!(WatchPriority::Medium.label(), "Medium");
        assert_eq!(WatchPriority::Normal.label(), "Normal");

        assert_eq!(WatchPriority::WatchFirst.badge_label(), Some("★ WATCH FIRST"));
        assert_eq!(WatchPriority::High.badge_label(), Some("▲ HIGH"));
        assert_eq!(WatchPriority::Medium.badge_label(), Some("● MED"));
        assert_eq!(WatchPriority::Normal.badge_label(), None);

        let mut ranks: Vec<u8> = WatchPriority::ALL.iter().map(|p| p.sort_rank()).collect();
        assert_eq!(ranks, vec![0, 1, 2, 3]);
        ranks.sort();
        assert_eq!(ranks, vec![0, 1, 2, 3]);

        assert!(LibrarySort::ALL.contains(&LibrarySort::Priority));
        assert_eq!(LibrarySort::Priority.label(), "Watch Priority");
    }
}
