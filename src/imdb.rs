use crate::db::{lookup_imdb_ratings_at_path, sync_imdb_ratings_from_gzip_reader};
use crate::media_service::{format_reqwest_error, resilient_client_builder, send_with_retry};
use crate::models::{CastMember, MediaCategory, MediaGenre, MediaItem, PaginatedResults};
use crate::tmdb::install_rustls_provider;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, ACCEPT_LANGUAGE, CONTENT_TYPE, USER_AGENT};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::Path;
use std::time::Duration;

const IMDB_SUGGESTION_BASE: &str = "https://v3.sg.media-imdb.com/suggestion";
pub const IMDB_RATINGS_DATASET_URL: &str = "https://datasets.imdbws.com/title.ratings.tsv.gz";
const OMDB_BASE_URL: &str = "https://www.omdbapi.com/";
const DESKTOP_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
pub const KEYLESS_API_USER_AGENT: &str = "CineVault-Desktop/1.0";

const DISCOVER_MOVIE_SEEDS: &[&str] = &[
    "the odyssey",
    "dune",
    "oppenheimer",
    "interstellar",
    "batman",
    "avengers",
    "sinners",
    "gladiator",
    "avatar",
    "mission impossible",
    "superman",
    "fantastic four",
];

const DISCOVER_SERIES_SEEDS: &[&str] = &[
    "severance",
    "breaking bad",
    "stranger things",
    "the last of us",
    "white lotus",
    "house of the dragon",
    "squid game",
    "the bear",
    "fallout",
    "shogun",
    "the boys",
    "daredevil",
];

const DISCOVER_ANIME_SEEDS: &[&str] = &[
    "frieren",
    "solo leveling",
    "attack on titan",
    "jujutsu kaisen",
    "demon slayer",
    "one piece",
    "chainsaw man",
    "spirited away",
    "dandadan",
    "vinland saga",
    "death note",
    "fullmetal alchemist",
];

pub(crate) fn genre_movie_titles(genre: MediaGenre) -> &'static [&'static str] {
    match genre {
        MediaGenre::All => DISCOVER_MOVIE_SEEDS,
        MediaGenre::Action => &[
            "john wick", "mad max fury road", "top gun maverick", "gladiator", "the dark knight",
            "mission impossible", "terminator 2", "die hard", "the raid", "extraction",
        ],
        MediaGenre::Adventure => &[
            "dune", "the lord of the rings", "indiana jones", "pirates of the caribbean",
            "avatar", "jurassic park", "the odyssey", "uncharted", "national treasure", "life of pi",
        ],
        MediaGenre::Animation => &[
            "spider-man into the spider-verse", "coco", "wall-e", "toy story", "the incredibles",
            "inside out", "up", "finding nemo", "ratatouille", "how to train your dragon",
        ],
        MediaGenre::Comedy => &[
            "superbad", "the hangover", "deadpool", "barbie", "knives out",
            "grand budapest hotel", "tropic thunder", "palm springs", "game night", "nice guys",
        ],
        MediaGenre::Crime => &[
            "the godfather", "goodfellas", "pulp fiction", "the departed", "no country for old men",
            "heat", "zodiac", "the batman", "sicario", "prisoners",
        ],
        MediaGenre::Drama => &[
            "oppenheimer", "the shawshank redemption", "parasite", "whiplash", "forrest gump",
            "past lives", "the holdovers", "green book", "12 angry men", "manchester by the sea",
        ],
        MediaGenre::Fantasy => &[
            "harry potter", "lord of the rings", "pan's labyrinth", "wicked", "stardust",
            "the green knight", "dungeons and dragons", "the chronicles of narnia", "pirates", "everything everywhere",
        ],
        MediaGenre::Horror => &[
            "sinners", "hereditary", "get out", "the conjuring", "a quiet place",
            "talk to me", "longlegs", "it follows", "the shining", "nosferatu",
        ],
        MediaGenre::Mystery => &[
            "knives out", "shutter island", "se7en", "gone girl", "memories of murder",
            "glass onion", "the prestige", "memento", "chinatown", "la confidential",
        ],
        MediaGenre::Romance => &[
            "la la land", "past lives", "pride and prejudice", "before sunrise", "notebook",
            "eternal sunshine", "about time", "anyone but you", "titanic", "call me by your name",
        ],
        MediaGenre::SciFi => &[
            "dune", "interstellar", "blade runner 2049", "inception", "arrival",
            "the matrix", "ex machina", "alien", "the martian", "dune part two",
            "project hail mary", "edge of tomorrow", "annihilation", "minority report", "the thing",
        ],
        MediaGenre::Thriller => &[
            "parasite", "no country for old men", "sicario", "prisoners", "nightcrawler",
            "gone girl", "se7en", "black swan", "the silence of the lambs", "conclave",
        ],
    }
}

pub(crate) fn genre_series_titles(genre: MediaGenre) -> &'static [&'static str] {
    match genre {
        MediaGenre::All => DISCOVER_SERIES_SEEDS,
        MediaGenre::Action => &[
            "the boys", "reacher", "daredevil", "jack ryan", "banshee",
            "the punisher", "warrior", "fallout", "vikings", "the mandalorian",
        ],
        MediaGenre::Adventure => &[
            "fallout", "shogun", "the last of us", "house of the dragon", "one piece",
            "game of thrones", "the witcher", "rings of power", "his dark materials", "lost",
        ],
        MediaGenre::Animation => &[
            "arcane", "invincible", "blue eye samurai", "avatar the last airbender", "x-men 97",
            "bojack horseman", "castlevania", "rick and morty", "gravity falls", "futurama",
        ],
        MediaGenre::Comedy => &[
            "the bear", "ted lasso", "abbott elementary", "schitt's creek", "fleabag",
            "only murders in the building", "the office", "parks and recreation", "succession", "barry",
        ],
        MediaGenre::Crime => &[
            "breaking bad", "better call saul", "true detective", "narcos", "ozark",
            "mindhunter", "the penguin", "the wire", "peaky blinders", "fargo",
        ],
        MediaGenre::Drama => &[
            "severance", "succession", "shogun", "the crown", "better call saul",
            "mad men", "the white lotus", "euphoria", "adolescence", "this is us",
        ],
        MediaGenre::Fantasy => &[
            "house of the dragon", "game of thrones", "stranger things", "the sandman", "the witcher",
            "wednesday", "shadow and bone", "wheel of time", "his dark materials", "good omens",
        ],
        MediaGenre::Horror => &[
            "the haunting of hill house", "midnight mass", "from", "the last of us", "yellowjackets",
            "penny dreadful", "american horror story", "marianne", "the fall of the house of usher", "evil",
        ],
        MediaGenre::Mystery => &[
            "severance", "true detective", "dark", "only murders in the building", "silo",
            "sherlock", "mr robot", "twin peaks", "broadchurch", "mare of easttown",
        ],
        MediaGenre::Romance => &[
            "bridgerton", "normal people", "outlander", "one day", "heartstopper",
            "emily in paris", "nobody wants this", "the summer i turned pretty", "fleabag", "crash landing on you",
        ],
        MediaGenre::SciFi => &[
            "severance", "dark", "silo", "black mirror", "fallout",
            "stranger things", "the expanse", "andor", "westworld", "foundation",
            "for all mankind", "devs", "scavengers reign", "altered carbon", "from",
        ],
        MediaGenre::Thriller => &[
            "squid game", "severance", "ozark", "mindhunter", "mr robot",
            "you", "the day of the jackal", "slow horses", "yellowjackets", "bodyguard",
        ],
    }
}

pub(crate) fn genre_anime_titles(genre: MediaGenre) -> &'static [&'static str] {
    match genre {
        MediaGenre::All => DISCOVER_ANIME_SEEDS,
        MediaGenre::Action => &[
            "solo leveling", "jujutsu kaisen", "attack on titan", "demon slayer", "chainsaw man",
            "one punch man", "bleach", "my hero academia", "sakamoto days", "kaiju no 8",
        ],
        MediaGenre::Adventure => &[
            "frieren", "one piece", "hunter x hunter", "fullmetal alchemist", "made in abyss",
            "delicious in dungeon", "mushoku tensei", "vinland saga", "dororo", "jojo",
        ],
        MediaGenre::Animation => DISCOVER_ANIME_SEEDS,
        MediaGenre::Comedy => &[
            "spy x family", "kaguya-sama", "bocchi the rock", "dandadan", "gintama",
            "konosuba", "mob psycho 100", "mashle", "saiki k", "grand blue",
        ],
        MediaGenre::Crime => &[
            "death note", "psycho-pass", "monster", "baccano", "91 days",
            "bungo stray dogs", "moriarty the patriot", "great pretender", "odd taxi", "banana fish",
        ],
        MediaGenre::Drama => &[
            "violet evergarden", "a silent voice", "your lie in april", "vinland saga", "oshi no ko",
            "fruits basket", "march comes in like a lion", "clannad", "grave of the fireflies", "apocalypse hotel",
        ],
        MediaGenre::Fantasy => &[
            "frieren", "solo leveling", "re:zero", "fullmetal alchemist", "mushoku tensei",
            "spirited away", "overlord", "black clover", "that time i got reincarnated as a slime", "dungeon meshi",
        ],
        MediaGenre::Horror => &[
            "parasyte", "tokyo ghoul", "hellsing ultimate", "another", "higurashi",
            "shiki", "uzumaki", "junji ito", "devilman crybaby", "dark gathering",
        ],
        MediaGenre::Mystery => &[
            "death note", "the apothecary diaries", "erased", "monster", "pluto",
            "hyouka", "link click", "summertime rendering", "odd taxi", "steins gate",
        ],
        MediaGenre::Romance => &[
            "your name", "kaguya-sama", "horimiya", "fruits basket", "toradora",
            "the fragrant flower blooms with dignity", "my dress-up darling", "blue box", "clannad", "a sign of affection",
        ],
        MediaGenre::SciFi => &[
            "steins gate", "cyberpunk edgerunners", "cowboy bebop", "psycho-pass", "code geass",
            "neon genesis evangelion", "ghost in the shell", "dr stone", "86", "trigun",
            "pluto", "parasyte", "summer time rendering", "planetes", "heavenly delusion",
        ],
        MediaGenre::Thriller => &[
            "death note", "attack on titan", "monster", "steins gate", "erased",
            "the promised neverland", "summertime rendering", "pluto", "parasyte", "code geass",
        ],
    }
}

fn normalize_seed_match_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut last_space = true;
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_space = false;
        } else if !last_space {
            out.push(' ');
            last_space = true;
        }
    }
    out.trim().to_string()
}

/// Returns `true` only on an exact normalized match against `DISCOVER_ANIME_SEEDS`
/// or any `genre_anime_titles` seed list (never partial substring matches).
pub(crate) fn is_known_anime_seed_title(title: &str) -> bool {
    let norm = normalize_seed_match_text(title);
    if norm.is_empty() {
        return false;
    }
    if DISCOVER_ANIME_SEEDS
        .iter()
        .any(|&seed| normalize_seed_match_text(seed) == norm)
    {
        return true;
    }
    for &genre in &MediaGenre::ALL {
        if genre_anime_titles(genre)
            .iter()
            .any(|&seed| normalize_seed_match_text(seed) == norm)
        {
            return true;
        }
    }
    false
}

fn has_word_bounded_match(haystack: &str, needle: &str) -> bool {
    if haystack.is_empty() || needle.is_empty() {
        return false;
    }
    if haystack == needle {
        return true;
    }
    let padded_h = format!(" {haystack} ");
    let padded_n = format!(" {needle} ");
    padded_h.contains(&padded_n)
}

/// Deterministically infer matching `MediaGenre` values for a title by checking
/// the local genre seed lists for `category` (exact matches prioritized over word-bounded matches).
pub fn infer_genres_from_seed_titles(title: &str, category: MediaCategory) -> Vec<MediaGenre> {
    let norm_title = normalize_seed_match_text(title);
    if norm_title.is_empty() {
        return Vec::new();
    }

    let mut exact_matches: Vec<MediaGenre> = Vec::new();
    let mut partial_matches: Vec<MediaGenre> = Vec::new();

    for &genre in &MediaGenre::ALL {
        if genre == MediaGenre::All {
            continue;
        }
        let lists: Vec<&'static [&'static str]> = match category {
            MediaCategory::Movies => vec![genre_movie_titles(genre)],
            MediaCategory::WebSeries => vec![genre_series_titles(genre)],
            MediaCategory::Anime => vec![genre_anime_titles(genre)],
            MediaCategory::All => vec![
                genre_movie_titles(genre),
                genre_series_titles(genre),
                genre_anime_titles(genre),
            ],
        };

        let mut is_exact = false;
        let mut is_partial = false;
        for list in lists {
            for &seed in list {
                let norm_seed = normalize_seed_match_text(seed);
                if norm_seed.is_empty() {
                    continue;
                }
                if norm_title == norm_seed {
                    is_exact = true;
                    break;
                } else if has_word_bounded_match(&norm_title, &norm_seed) {
                    is_partial = true;
                }
            }
            if is_exact {
                break;
            }
        }

        if is_exact {
            exact_matches.push(genre);
        } else if is_partial {
            partial_matches.push(genre);
        }
    }

    for g in partial_matches {
        if !exact_matches.contains(&g) {
            exact_matches.push(g);
        }
    }
    exact_matches
}

fn genre_discover_seeds(
    category: MediaCategory,
    genre: MediaGenre,
) -> Vec<(String, Option<&'static str>, bool)> {
    let g_label = genre.label();
    match category {
        MediaCategory::Movies => {
            let mut seeds = vec![(format!("{g_label} movies"), Some("movie"), false)];
            for &t in genre_movie_titles(genre) {
                seeds.push((t.to_string(), Some("movie"), false));
            }
            seeds
        }
        MediaCategory::WebSeries => {
            let mut seeds = vec![(format!("best {g_label} series"), Some("tv"), false)];
            for &t in genre_series_titles(genre) {
                seeds.push((t.to_string(), Some("tv"), false));
            }
            seeds
        }
        MediaCategory::Anime => {
            let mut seeds = vec![(format!("popular {g_label} anime"), None, true)];
            for &t in genre_anime_titles(genre) {
                seeds.push((t.to_string(), None, true));
            }
            seeds
        }
        MediaCategory::All => {
            let mut combined = Vec::new();
            let movies = genre_movie_titles(genre);
            let series = genre_series_titles(genre);
            let anime = genre_anime_titles(genre);
            let max_len = movies.len().min(series.len()).min(anime.len()).min(6);
            for i in 0..max_len {
                combined.push((movies[i].to_string(), Some("movie"), false));
                combined.push((series[i].to_string(), Some("tv"), false));
                combined.push((anime[i].to_string(), None, true));
            }
            combined
        }
    }
}

#[derive(Clone)]
pub struct ImdbClient {
    http: reqwest::Client,
}

impl ImdbClient {
    pub fn new() -> Result<Self, String> {
        install_rustls_provider();

        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        headers.insert(ACCEPT_LANGUAGE, HeaderValue::from_static("en-US,en;q=0.9"));

        let http = resilient_client_builder()
            .default_headers(headers)
            .user_agent(DESKTOP_USER_AGENT)
            .build()
            .map_err(|e| format!("Failed to initialize IMDb HTTP client: {e}"))?;

        Ok(Self { http })
    }

    pub fn http_client(&self) -> &reqwest::Client {
        &self.http
    }

    /// Build IMDb suggestion endpoint URL:
    /// `https://v3.sg.media-imdb.com/suggestion/{first_char}/{encoded_query}.json`
    pub fn suggestion_url(query: &str) -> String {
        let trimmed = query.trim();
        let first_char = trimmed
            .chars()
            .next()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .unwrap_or('x');
        let encoded = encode_uri_component(trimmed);
        format!("{IMDB_SUGGESTION_BASE}/{first_char}/{encoded}.json")
    }

    /// Download `https://datasets.imdbws.com/title.ratings.tsv.gz` and bulk-insert into `imdb_ratings`.
    pub async fn download_and_sync_ratings(&self, db_path: &Path) -> Result<usize, String> {
        let resp = send_with_retry(|| {
            self.http
                .get(IMDB_RATINGS_DATASET_URL)
                .header(ACCEPT, "*/*")
                .timeout(Duration::from_secs(90))
        })
        .await?;

        if !resp.status().is_success() {
            return Err(format!(
                "IMDb ratings dataset HTTP {}",
                resp.status().as_u16()
            ));
        }

        let bytes = resp
            .bytes()
            .await
            .map_err(|e| format_reqwest_error(&e))?;

        let db_path_owned = db_path.to_path_buf();
        tokio::task::spawn_blocking(move || {
            sync_imdb_ratings_from_gzip_reader(&db_path_owned, std::io::Cursor::new(bytes))
        })
        .await
        .map_err(|e| format!("IMDb ratings sync task failed: {e}"))?
    }

    /// Resolve the best IMDb `tt...` ID for a title/year/type via IMDb Suggestion JSON,
    /// preferring exact release year and lowest popularity `rank`.
    pub async fn resolve_imdb_id_by_title(
        &self,
        title: &str,
        year: &str,
        is_series: bool,
    ) -> Option<String> {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            return None;
        }
        let url = Self::suggestion_url(trimmed);
        let resp = send_with_retry(|| self.http.get(&url)).await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let val: Value = resp.json().await.ok()?;
        pick_best_suggestion_imdb_id(&val, trimmed, year, is_series)
    }

    /// Keyless live autocomplete via IMDb Suggestion JSON API.
    pub async fn autocomplete(
        &self,
        query: &str,
        category: MediaCategory,
    ) -> Result<Vec<MediaItem>, String> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        let mut ranked = self.fetch_suggestions_with_rank(trimmed).await?;
        ranked.retain(|(item, _)| matches_category(item, category));
        ranked.truncate(8);
        Ok(ranked.into_iter().map(|(item, _)| item).collect())
    }

    /// Keyless primary search via IMDb Suggestion JSON API + optional OMDb API pagination/merge.
    pub async fn search(
        &self,
        query: &str,
        category: MediaCategory,
        page: u32,
        omdb_api_key: &str,
    ) -> Result<PaginatedResults, String> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(PaginatedResults {
                items: Vec::new(),
                page: 1,
                total_pages: 1,
            });
        }

        let mut items = Vec::new();
        let mut seen = HashSet::new();

        let suggestion_err = if page <= 1 {
            match self.fetch_suggestions_with_rank(trimmed).await {
                Ok(suggested) => {
                    for (item, _) in suggested {
                        if matches_category(&item, category) && seen.insert(item.imdb_id.clone()) {
                            items.push(item);
                        }
                    }
                    None
                }
                Err(err) => Some(err),
            }
        } else {
            None
        };

        let omdb_key = omdb_api_key.trim();
        if !omdb_key.is_empty() {
            if let Ok(omdb_res) = self.omdb_search(omdb_key, trimmed, category, page).await {
                for item in omdb_res.items {
                    if matches_category(&item, category) && seen.insert(item.imdb_id.clone()) {
                        items.push(item);
                    }
                }
                if page > 1 {
                    return Ok(PaginatedResults {
                        items,
                        page: omdb_res.page,
                        total_pages: omdb_res.total_pages,
                    });
                }
            }
        }

        if items.is_empty() {
            if let Some(err) = suggestion_err {
                return Err(err);
            }
        }

        Ok(PaginatedResults {
            items,
            page: page.max(1),
            total_pages: 1,
        })
    }

    /// Native keyless Discover powered by IMDb Suggestion JSON + `imdb_ratings` dataset.
    #[allow(dead_code)]
    pub async fn fetch_discover(
        &self,
        category: MediaCategory,
        page: u32,
        db_path: &Path,
    ) -> Result<PaginatedResults, String> {
        self.fetch_discover_with_genre(category, MediaGenre::All, page, db_path)
            .await
    }

    /// Native keyless Discover filtered by `(category, genre)`.
    pub async fn fetch_discover_with_genre(
        &self,
        category: MediaCategory,
        genre: MediaGenre,
        page: u32,
        db_path: &Path,
    ) -> Result<PaginatedResults, String> {
        let page_num = page.max(1);
        let seeds: Vec<(String, Option<&'static str>, bool)> = if genre == MediaGenre::All {
            match category {
                MediaCategory::Movies => DISCOVER_MOVIE_SEEDS
                    .iter()
                    .map(|&s| (s.to_string(), Some("movie"), false))
                    .collect(),
                MediaCategory::WebSeries => DISCOVER_SERIES_SEEDS
                    .iter()
                    .map(|&s| (s.to_string(), Some("tv"), false))
                    .collect(),
                MediaCategory::Anime => DISCOVER_ANIME_SEEDS
                    .iter()
                    .map(|&s| (s.to_string(), None, true))
                    .collect(),
                MediaCategory::All => {
                    let mut combined = Vec::new();
                    for i in 0..6 {
                        combined.push((DISCOVER_MOVIE_SEEDS[i].to_string(), Some("movie"), false));
                        combined.push((DISCOVER_SERIES_SEEDS[i].to_string(), Some("tv"), false));
                        combined.push((DISCOVER_ANIME_SEEDS[i].to_string(), None, true));
                    }
                    combined
                }
            }
        } else {
            genre_discover_seeds(category, genre)
        };

        let mut handles = Vec::with_capacity(seeds.len());
        for (seed_owned, expected_type, force_anime) in seeds {
            let client = self.clone();
            let type_owned = expected_type.map(str::to_string);
            handles.push(tokio::spawn(async move {
                let res = client.fetch_suggestions_with_rank(&seed_owned).await;
                (res, type_owned, force_anime)
            }));
        }

        let mut collected: Vec<(MediaItem, i64)> = Vec::new();
        let mut seen = HashSet::new();
        let mut last_err: Option<String> = None;

        for handle in handles {
            let Ok((res, expected_type, force_anime)) = handle.await else {
                continue;
            };
            match res {
                Ok(entries) => {
                    for (mut item, rank) in entries {
                        if item.poster_path.is_empty() {
                            continue;
                        }
                        if let Some(ref req_type) = expected_type {
                            if item.media_type != *req_type {
                                continue;
                            }
                        }
                        if force_anime {
                            item.is_anime = true;
                        }
                        if genre != MediaGenre::All && item.genres.is_empty() {
                            item.genres.push(genre.label().to_string());
                        }
                        if seen.insert(item.imdb_id.clone()) {
                            collected.push((item, rank));
                            // Keep top hits per seed for diverse Discover grid
                            if collected.len() >= 48 {
                                break;
                            }
                        }
                    }
                }
                Err(e) => last_err = Some(e),
            }
        }

        if collected.is_empty() {
            return Err(last_err.unwrap_or_else(|| "IMDb Discover returned no titles".to_string()));
        }

        // Hydrate official IMDb ratings from local `imdb_ratings` dataset
        let ids: Vec<String> = collected.iter().map(|(it, _)| it.imdb_id.clone()).collect();
        let ratings_map = lookup_imdb_ratings_at_path(db_path, &ids).unwrap_or_default();
        for (item, _) in &mut collected {
            if let Some(&(avg, _votes)) = ratings_map.get(&item.imdb_id) {
                item.imdb_rating = round_one_decimal(avg);
            }
        }

        // Sort by IMDb popularity rank ascending (most popular titles first)
        collected.sort_by_key(|(item, rank)| {
            let has_rating_boost = if item.imdb_rating > 0.0 { 0 } else { 1 };
            (has_rating_boost, *rank)
        });

        let items: Vec<MediaItem> = collected.into_iter().map(|(item, _)| item).collect();
        Ok(paginate_slice(items, page_num, 24))
    }

    pub async fn fetch_suggestion_items(
        &self,
        query: &str,
        category: MediaCategory,
    ) -> Result<Vec<MediaItem>, String> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        let ranked = self.fetch_suggestions_with_rank(trimmed).await?;
        Ok(ranked
            .into_iter()
            .map(|(item, _)| item)
            .filter(|item| matches_category(item, category))
            .collect())
    }

    async fn fetch_suggestions_with_rank(&self, query: &str) -> Result<Vec<(MediaItem, i64)>, String> {
        let url = Self::suggestion_url(query);
        let resp = send_with_retry(|| self.http.get(&url)).await?;

        if !resp.status().is_success() {
            return Err(format!("IMDb suggestion HTTP {}", resp.status().as_u16()));
        }

        let val: Value = resp.json().await.map_err(|e| {
            if e.is_timeout() || e.is_connect() || e.is_request() {
                format_reqwest_error(&e)
            } else {
                format!("Failed to parse IMDb suggestion JSON: {e}")
            }
        })?;

        Ok(parse_suggestion_with_rank(&val))
    }

    /// Fetch IMDb rating (from local `imdb_ratings` dataset) and full details/Rotten Tomatoes
    /// from OMDb (`https://www.omdbapi.com/?apikey={OMDB_API_KEY}&i={imdb_id}&plot=full`) when configured.
    pub async fn fetch_imdb_details(
        &self,
        imdb_id: &str,
        omdb_api_key: &str,
        db_path: &Path,
    ) -> Result<MediaItem, String> {
        let clean_id = imdb_id.trim();
        if !clean_id.starts_with("tt") {
            return Err(format!("Invalid IMDb title ID: '{clean_id}'"));
        }

        let db_path_owned = db_path.to_path_buf();
        let id_owned = clean_id.to_string();
        let local_rating = tokio::task::spawn_blocking(move || {
            lookup_imdb_ratings_at_path(&db_path_owned, &[id_owned])
        })
        .await
        .ok()
        .and_then(Result::ok)
        .and_then(|m| m.get(clean_id).copied())
        .map(|(avg, _)| round_one_decimal(avg))
        .unwrap_or(0.0);

        let omdb_key = omdb_api_key.trim();
        if !omdb_key.is_empty() {
            match self.fetch_omdb_title_details(omdb_key, clean_id).await {
                Ok(mut omdb_item) => {
                    // Prefer official IMDb dataset rating if present; else keep OMDb's imdbRating
                    if local_rating > 0.0 {
                        omdb_item.imdb_rating = local_rating;
                    }
                    return Ok(omdb_item);
                }
                Err(err) if local_rating <= 0.0 => return Err(err),
                Err(_) => {}
            }
        }

        if local_rating > 0.0 {
            return Ok(MediaItem {
                imdb_id: clean_id.to_string(),
                tmdb_id: 0,
                media_type: "movie".to_string(),
                is_anime: false,
                title: String::new(),
                original_title: String::new(),
                tagline: String::new(),
                overview: String::new(),
                release_year: String::new(),
                poster_path: String::new(),
                backdrop_path: String::new(),
                imdb_rating: local_rating,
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
            });
        }

        Err(format!(
            "No local IMDb dataset rating yet for '{clean_id}' and OMDb API key is not configured"
        ))
    }

    async fn omdb_search(
        &self,
        api_key: &str,
        query: &str,
        category: MediaCategory,
        page: u32,
    ) -> Result<PaginatedResults, String> {
        let mut params = vec![
            ("apikey", api_key.to_string()),
            ("s", query.to_string()),
            ("page", page.max(1).to_string()),
        ];
        match category {
            MediaCategory::Movies => params.push(("type", "movie".to_string())),
            MediaCategory::WebSeries => params.push(("type", "series".to_string())),
            MediaCategory::All | MediaCategory::Anime => {}
        }

        let resp = send_with_retry(|| self.http.get(OMDB_BASE_URL).query(&params)).await?;

        if !resp.status().is_success() {
            return Err(format!("OMDb HTTP {}", resp.status().as_u16()));
        }

        let val: Value = resp.json().await.map_err(|e| {
            if e.is_timeout() || e.is_connect() || e.is_request() {
                format_reqwest_error(&e)
            } else {
                format!("Failed to parse OMDb JSON: {e}")
            }
        })?;

        parse_omdb_search_response(&val, page)
    }

    pub(crate) async fn fetch_omdb_title_details(
        &self,
        api_key: &str,
        imdb_id: &str,
    ) -> Result<MediaItem, String> {
        let resp = send_with_retry(|| {
            self.http
                .get(OMDB_BASE_URL)
                .query(&[("apikey", api_key), ("i", imdb_id), ("plot", "full")])
        })
        .await?;

        if !resp.status().is_success() {
            return Err(format!("OMDb title HTTP {}", resp.status().as_u16()));
        }

        let val: Value = resp.json().await.map_err(|e| {
            if e.is_timeout() || e.is_connect() || e.is_request() {
                format_reqwest_error(&e)
            } else {
                format!("Failed to parse OMDb title JSON: {e}")
            }
        })?;

        parse_omdb_detail_response(&val)
            .ok_or_else(|| "OMDb returned invalid or missing title details".to_string())
    }

    /// Keyless fallback that scrapes `https://www.imdb.com/title/{imdb_id}/` `<script type="application/ld+json">`
    /// for synopsis (`overview`), `genres`, `runtime` (minutes), `imdb_rating`, `poster_path`, and `cast`.
    #[allow(dead_code)]
    pub async fn fetch_imdb_json_ld_details(&self, imdb_id: &str) -> Option<MediaItem> {
        let clean_id = imdb_id.trim();
        if !clean_id.starts_with("tt") {
            return None;
        }
        let url = format!("https://www.imdb.com/title/{clean_id}/");
        let resp = send_with_retry(|| {
            self.http
                .get(&url)
                .header(ACCEPT, "text/html,application/xhtml+xml")
                .header(ACCEPT_LANGUAGE, "en-US,en;q=0.9")
        })
        .await
        .ok()?;

        if !resp.status().is_success() {
            return None;
        }

        let html = resp.text().await.ok()?;
        parse_imdb_json_ld_html(&html, clean_id)
    }
}

/// Decodes common HTML entities (`&amp;`, `&apos;`, `&#39;`, `&quot;`, `&lt;`, `&gt;`, `&nbsp;`,
/// and numeric `&#NNN;` / `&#xHH;`) cleanly without external crates.
pub fn unescape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let tail = &rest[amp..];
        if let Some(semi) = tail[..tail.len().min(12)].find(';') {
            let entity = &tail[1..semi];
            let decoded = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" | "#39" | "#x27" | "#X27" => Some('\''),
                "nbsp" => Some(' '),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    u32::from_str_radix(&entity[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                }
                _ if entity.starts_with('#') => {
                    entity[1..].parse::<u32>().ok().and_then(char::from_u32)
                }
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                rest = &tail[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = &tail[1..];
    }
    out.push_str(rest);
    out
}

/// Parses ISO-8601 duration strings such as `"PT2H35M"`, `"PT45M"`, or `"PT2H"` into minutes.
pub fn parse_iso8601_duration_minutes(duration: &str) -> i32 {
    let trimmed = duration.trim().to_ascii_uppercase();
    let Some(t_idx) = trimmed.find("PT") else {
        return 0;
    };
    let rest = &trimmed[t_idx + 2..];
    let mut total_mins: i32 = 0;
    let mut num_buf = String::new();
    for ch in rest.chars() {
        if ch.is_ascii_digit() {
            num_buf.push(ch);
        } else {
            let n = num_buf.parse::<i32>().unwrap_or(0);
            num_buf.clear();
            match ch {
                'H' => total_mins = total_mins.saturating_add(n.saturating_mul(60)),
                'M' => total_mins = total_mins.saturating_add(n),
                'S' => {
                    if total_mins == 0 && n > 0 {
                        total_mins = (n + 30) / 60;
                    }
                }
                _ => {}
            }
        }
    }
    total_mins
}

/// Extracts a `MediaItem` from an IMDb title page's `<script type="application/ld+json">` block.
pub fn parse_imdb_json_ld_html(html: &str, imdb_id: &str) -> Option<MediaItem> {
    let lower = html.to_ascii_lowercase();
    let mut search_from = 0usize;

    while let Some(rel_start) = lower[search_from..].find("<script") {
        let tag_start = search_from + rel_start;
        let Some(rel_gt) = lower[tag_start..].find('>') else {
            break;
        };
        let header = &lower[tag_start..tag_start + rel_gt + 1];
        let body_start = tag_start + rel_gt + 1;
        let Some(rel_close) = lower[body_start..].find("</script>") else {
            break;
        };
        let body_end = body_start + rel_close;
        search_from = body_end + "</script>".len();

        if !header.contains("application/ld+json") {
            continue;
        }
        let json_raw = html[body_start..body_end].trim();
        let Ok(val) = serde_json::from_str::<Value>(json_raw) else {
            continue;
        };

        let ld_type = val.get("@type").and_then(Value::as_str).unwrap_or("");
        let has_media_fields = !ld_type.is_empty()
            || val.get("description").is_some()
            || val.get("genre").is_some()
            || val.get("duration").is_some();
        if !has_media_fields {
            continue;
        }

        let media_type = if ld_type.eq_ignore_ascii_case("TVSeries")
            || ld_type.eq_ignore_ascii_case("TVMiniSeries")
        {
            "tv"
        } else {
            "movie"
        };

        let title = val
            .get("name")
            .or_else(|| val.get("headline"))
            .and_then(Value::as_str)
            .map(unescape_html)
            .map(|s| s.trim().to_string())
            .unwrap_or_default();

        let overview = val
            .get("description")
            .and_then(Value::as_str)
            .map(unescape_html)
            .map(|s| s.trim().to_string())
            .unwrap_or_default();

        let genres: Vec<String> = match val.get("genre") {
            Some(Value::Array(arr)) => arr
                .iter()
                .filter_map(Value::as_str)
                .map(unescape_html)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect(),
            Some(Value::String(s)) => s
                .split(',')
                .map(unescape_html)
                .map(|g| g.trim().to_string())
                .filter(|g| !g.is_empty())
                .collect(),
            _ => Vec::new(),
        };

        let runtime = val
            .get("duration")
            .and_then(Value::as_str)
            .map(parse_iso8601_duration_minutes)
            .unwrap_or(0);

        let imdb_rating = val
            .get("aggregateRating")
            .and_then(|ar| ar.get("ratingValue"))
            .and_then(|rv| {
                rv.as_f64()
                    .or_else(|| rv.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
            })
            .map(round_one_decimal)
            .unwrap_or(0.0);

        let poster_raw = match val.get("image") {
            Some(Value::String(s)) => s.trim(),
            Some(Value::Object(obj)) => obj.get("url").and_then(Value::as_str).unwrap_or("").trim(),
            _ => "",
        };
        let poster_path = if poster_raw.is_empty() {
            String::new()
        } else {
            resize_imdb_poster_url(poster_raw)
        };

        let release_year = val
            .get("datePublished")
            .and_then(Value::as_str)
            .map(|s| s.trim().chars().take(4).collect::<String>())
            .filter(|y| y.len() == 4 && y.chars().all(|c| c.is_ascii_digit()))
            .unwrap_or_default();

        let cast: Vec<CastMember> = match val.get("actor") {
            Some(Value::Array(arr)) => arr
                .iter()
                .filter_map(|a| a.get("name").and_then(Value::as_str))
                .map(unescape_html)
                .map(|n| n.trim().to_string())
                .filter(|n| !n.is_empty())
                .take(12)
                .map(|name| CastMember {
                    id: 0,
                    name,
                    character: String::new(),
                    profile_path: String::new(),
                })
                .collect(),
            Some(Value::Object(obj)) => obj
                .get("name")
                .and_then(Value::as_str)
                .map(unescape_html)
                .map(|n| n.trim().to_string())
                .filter(|n| !n.is_empty())
                .map(|name| {
                    vec![CastMember {
                        id: 0,
                        name,
                        character: String::new(),
                        profile_path: String::new(),
                    }]
                })
                .unwrap_or_default(),
            _ => Vec::new(),
        };

        return Some(MediaItem {
            imdb_id: imdb_id.trim().to_string(),
            tmdb_id: 0,
            media_type: media_type.to_string(),
            is_anime: false,
            title,
            original_title: String::new(),
            tagline: String::new(),
            overview,
            release_year,
            poster_path,
            backdrop_path: String::new(),
            imdb_rating,
            tmdb_rating: 0.0,
            data_source: "IMDb".to_string(),
            genres,
            runtime,
            total_seasons: 0,
            total_episodes: 0,
            season_episode_counts: Vec::new(),
            season_episode_runtimes: Vec::new(),
            cast,
            trailer_url: None,
            watch_providers: None,
            rotten_tomatoes: None,
            metacritic_score: None,
        });
    }

    None
}

fn empty_keyless_media_item(media_type: &str, is_anime: bool, source: &str) -> MediaItem {
    MediaItem {
        imdb_id: String::new(),
        tmdb_id: 0,
        media_type: media_type.to_string(),
        is_anime,
        title: String::new(),
        original_title: String::new(),
        tagline: String::new(),
        overview: String::new(),
        release_year: String::new(),
        poster_path: String::new(),
        backdrop_path: String::new(),
        imdb_rating: 0.0,
        tmdb_rating: 0.0,
        data_source: source.to_string(),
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
    }
}

/// Strips HTML tags (`<p>`, `<b>`, `<i>`, `<br>`, etc.), decodes HTML entities, and collapses whitespace.
pub fn strip_html_tags(input: &str) -> String {
    let mut plain = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            let start = i + 1;
            if let Some(rel_end) = input[start..].find('>') {
                let tag_inner = input[start..start + rel_end].trim_start().to_ascii_lowercase();
                if tag_inner.starts_with("br")
                    || tag_inner.starts_with("/p")
                    || tag_inner.starts_with("/div")
                    || tag_inner.starts_with("/li")
                {
                    plain.push(' ');
                }
                i = start + rel_end + 1;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap_or('\0');
        plain.push(ch);
        i += ch.len_utf8();
    }
    let decoded = unescape_html(&plain);
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Cleans MyAnimeList / Jikan synopses by removing trailing `[Written by MAL Rewrite]` attribution.
pub fn clean_jikan_synopsis(raw: &str) -> String {
    let mut text = unescape_html(raw).trim().to_string();
    const MAL_SUFFIX: &str = "[written by mal rewrite]";
    loop {
        let lower = text.to_ascii_lowercase();
        if let Some(stripped_len) = lower.strip_suffix(MAL_SUFFIX).map(|prefix| prefix.len()) {
            text.truncate(stripped_len);
            text = text.trim_end().to_string();
        } else {
            break;
        }
    }
    let lower = text.to_ascii_lowercase();
    if lower.starts_with("no synopsis information has been added") {
        return String::new();
    }
    text.trim().to_string()
}

/// Parses Jikan duration strings such as `"24 min per ep"`, `"1 hr 52 min"`, or `"45 min"` into minutes.
pub fn parse_jikan_duration_minutes(duration: &str) -> i32 {
    let tokens: Vec<&str> = duration.split_whitespace().collect();
    let mut total_mins: i32 = 0;
    let mut i = 0usize;
    while i + 1 < tokens.len() {
        if let Ok(n) = tokens[i].parse::<i32>() {
            let unit = tokens[i + 1].to_ascii_lowercase();
            if unit.starts_with("hr") || unit.starts_with("hour") {
                total_mins = total_mins.saturating_add(n.saturating_mul(60));
                i += 2;
                continue;
            } else if unit.starts_with("min") {
                total_mins = total_mins.saturating_add(n);
                i += 2;
                continue;
            } else if unit.starts_with("sec") {
                if total_mins == 0 && n > 0 {
                    total_mins = (n + 30) / 60;
                }
                i += 2;
                continue;
            }
        }
        i += 1;
    }
    total_mins
}

pub fn parse_wikidata_qid(val: &Value) -> Option<String> {
    val.get("query")?
        .get("search")?
        .as_array()?
        .first()?
        .get("title")?
        .as_str()
        .map(str::trim)
        .filter(|s| s.starts_with('Q') && s.len() > 1)
        .map(str::to_string)
}

pub fn parse_wikidata_entity_sitelink_and_desc(
    val: &Value,
    qid: &str,
) -> (Option<String>, Option<String>) {
    let Some(entity) = val.get("entities").and_then(|e| e.get(qid)) else {
        return (None, None);
    };
    let sitelink_title = entity
        .get("sitelinks")
        .and_then(|s| s.get("enwiki"))
        .and_then(|w| w.get("title"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let en_desc = entity
        .get("descriptions")
        .and_then(|d| d.get("en"))
        .and_then(|en| en.get("value"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    (sitelink_title, en_desc)
}

fn parse_wikidata_claim_i64(claims: &serde_json::Map<String, Value>, prop: &str) -> Option<i64> {
    let arr = claims.get(prop)?.as_array()?;
    for claim in arr {
        let Some(dv) = claim
            .get("mainsnak")
            .and_then(|m| m.get("datavalue"))
            .and_then(|d| d.get("value"))
        else {
            continue;
        };
        let parsed = match dv {
            Value::String(s) => s.trim().parse::<i64>().ok(),
            Value::Number(n) => n.as_i64(),
            _ => None,
        };
        if let Some(id) = parsed.filter(|&v| v > 0) {
            return Some(id);
        }
    }
    None
}

/// Parses Wikidata `P4983` (TMDB TV series ID) and `P4947` (TMDB movie ID) claims.
/// Checks the property matching `is_series` first, then falls back to the other property if only one exists.
pub fn parse_wikidata_tmdb_id(val: &Value, qid: &str, is_series: bool) -> Option<i64> {
    let claims = val
        .get("entities")
        .and_then(|e| e.get(qid))
        .and_then(|q| q.get("claims"))
        .and_then(Value::as_object)?;
    let (primary, fallback) = if is_series {
        ("P4983", "P4947")
    } else {
        ("P4947", "P4983")
    };
    parse_wikidata_claim_i64(claims, primary).or_else(|| parse_wikidata_claim_i64(claims, fallback))
}

/// Keyless Wikidata `P4947` (TMDB movie ID) / `P4983` (TMDB TV series ID) lookup via `haswbstatement:P345={imdb_id}`.
pub async fn fetch_wikidata_tmdb_id(
    client: &reqwest::Client,
    imdb_id: &str,
    is_series: bool,
) -> Option<i64> {
    let clean_imdb = imdb_id.trim();
    if !clean_imdb.starts_with("tt") {
        return None;
    }
    let stmt_query = encode_uri_component(&format!("haswbstatement:P345={clean_imdb}"));
    let search_url = format!(
        "https://www.wikidata.org/w/api.php?action=query&list=search&srsearch={stmt_query}&format=json"
    );
    let search_val = send_keyless_json_get(client, &search_url).await?;
    let qid = parse_wikidata_qid(&search_val)?;
    let entity_url = format!(
        "https://www.wikidata.org/w/api.php?action=wbgetentities&ids={qid}&props=claims|sitelinks|descriptions&sitefilter=enwiki&format=json"
    );
    let entity_val = send_keyless_json_get(client, &entity_url).await?;
    parse_wikidata_tmdb_id(&entity_val, &qid, is_series)
}

/// Parses Wikidata `P2047` (duration) claim into whole commercial-free minutes.
pub fn parse_wikidata_episode_runtime_minutes(val: &Value, qid: &str) -> Option<i32> {
    let claims = val
        .get("entities")
        .and_then(|e| e.get(qid))
        .and_then(|q| q.get("claims"))
        .and_then(|c| c.get("P2047"))
        .and_then(Value::as_array)?;

    for claim in claims {
        let Some(dv) = claim
            .get("mainsnak")
            .and_then(|m| m.get("datavalue"))
            .and_then(|d| d.get("value"))
        else {
            continue;
        };
        let amount_raw = dv
            .get("amount")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let Ok(amount_f) = amount_raw.trim_start_matches('+').parse::<f64>() else {
            continue;
        };
        if !amount_f.is_finite() || amount_f <= 0.0 {
            continue;
        }
        let unit = dv.get("unit").and_then(Value::as_str).unwrap_or("");
        let mins = if unit.ends_with("/Q11574") {
            (amount_f / 60.0).round() as i32
        } else if unit.ends_with("/Q11570") {
            (amount_f * 60.0).round() as i32
        } else {
            amount_f.round() as i32
        };
        if (1..=600).contains(&mins) {
            return Some(mins);
        }
    }
    None
}

/// Keyless Wikidata `P2047` (duration) lookup via `haswbstatement:P345={imdb_id}`.
pub async fn fetch_wikidata_episode_runtime_minutes(
    client: &reqwest::Client,
    imdb_id: &str,
) -> Option<i32> {
    let clean_imdb = imdb_id.trim();
    if !clean_imdb.starts_with("tt") {
        return None;
    }
    let stmt_query = encode_uri_component(&format!("haswbstatement:P345={clean_imdb}"));
    let search_url = format!(
        "https://www.wikidata.org/w/api.php?action=query&list=search&srsearch={stmt_query}&format=json"
    );
    let search_val = send_keyless_json_get(client, &search_url).await?;
    let qid = parse_wikidata_qid(&search_val)?;
    let entity_url = format!(
        "https://www.wikidata.org/w/api.php?action=wbgetentities&ids={qid}&props=claims&format=json"
    );
    let entity_val = send_keyless_json_get(client, &entity_url).await?;
    parse_wikidata_episode_runtime_minutes(&entity_val, &qid)
}

pub fn parse_wikipedia_search_title(val: &Value, target_title: &str) -> Option<String> {
    let results = val.get("query")?.get("search")?.as_array()?;
    let target_norm = normalize_title_for_match(target_title);
    let mut best: Option<(i32, String)> = None;

    for (idx, entry) in results.iter().enumerate() {
        let Some(title) = entry
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let lower = title.to_ascii_lowercase();
        if lower.contains("(disambiguation)") {
            continue;
        }
        let norm = normalize_title_for_match(title);
        let mut score = -(idx as i32);
        if norm == target_norm {
            score += 100;
        } else if !target_norm.is_empty() && norm.contains(&target_norm) {
            score += 40;
        }
        if best.as_ref().is_none_or(|(best_s, _)| score > *best_s) {
            best = Some((score, title.to_string()));
        }
    }

    best.map(|(_, t)| t)
}

pub fn parse_wikipedia_extract_response(val: &Value) -> Option<String> {
    let pages = val.get("query")?.get("pages")?.as_object()?;
    for page in pages.values() {
        if page.get("missing").is_some() {
            continue;
        }
        if let Some(extract) = page
            .get("extract")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if !extract.ends_with("may refer to:") {
                return Some(extract.to_string());
            }
        }
    }
    None
}

async fn send_keyless_json_get(client: &reqwest::Client, url: &str) -> Option<Value> {
    let resp = send_with_retry(|| {
        client
            .get(url)
            .header(USER_AGENT, KEYLESS_API_USER_AGENT)
            .header(ACCEPT, "application/json")
    })
    .await
    .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    resp.json::<Value>().await.ok()
}

/// Universal keyless Wikidata (`P345` IMDb ID) + Wikipedia Summary API resolver for Movies, Web Series, and Anime.
/// Reuses the single `wbgetentities` call to extract both the Wikipedia sitelink/description and TMDB ID (`P4947`/`P4983`).
pub async fn fetch_wikipedia_synopsis_and_tmdb_id(
    client: &reqwest::Client,
    imdb_id: &str,
    title: &str,
    year: &str,
    is_series: bool,
    is_anime: bool,
) -> (Option<String>, Option<i64>) {
    let clean_imdb = imdb_id.trim();
    let mut enwiki_title: Option<String> = None;
    let mut wikidata_desc: Option<String> = None;
    let mut wikidata_tmdb_id: Option<i64> = None;

    // Step A: Exact IMDb ID (P345) -> Wikidata entity -> claims + enwiki sitelink
    if clean_imdb.starts_with("tt") {
        let stmt_query = encode_uri_component(&format!("haswbstatement:P345={clean_imdb}"));
        let search_url = format!(
            "https://www.wikidata.org/w/api.php?action=query&list=search&srsearch={stmt_query}&format=json"
        );
        if let Some(search_val) = send_keyless_json_get(client, &search_url).await {
            if let Some(qid) = parse_wikidata_qid(&search_val) {
                let entity_url = format!(
                    "https://www.wikidata.org/w/api.php?action=wbgetentities&ids={qid}&props=claims|sitelinks|descriptions&sitefilter=enwiki&format=json"
                );
                if let Some(entity_val) = send_keyless_json_get(client, &entity_url).await {
                    let (site, desc) = parse_wikidata_entity_sitelink_and_desc(&entity_val, &qid);
                    enwiki_title = site;
                    wikidata_desc = desc;
                    wikidata_tmdb_id = parse_wikidata_tmdb_id(&entity_val, &qid, is_series);
                }
            }
        }
    }

    // Step B: Title + Year Wikipedia Search fallback if P345 has no enwiki sitelink
    if enwiki_title.is_none() && !title.trim().is_empty() {
        let type_hint = if is_anime {
            "anime"
        } else if is_series {
            "TV series"
        } else {
            "film"
        };
        let mut terms = vec![title.trim()];
        if !year.trim().is_empty() {
            terms.push(year.trim());
        }
        terms.push(type_hint);
        let encoded_query = encode_uri_component(&terms.join(" "));
        let wiki_search_url = format!(
            "https://en.wikipedia.org/w/api.php?action=query&list=search&srsearch={encoded_query}&srlimit=3&format=json"
        );
        if let Some(search_val) = send_keyless_json_get(client, &wiki_search_url).await {
            enwiki_title = parse_wikipedia_search_title(&search_val, title);
        }
    }

    // Step C: Extract clean plain-text synopsis
    if let Some(wiki_title) = enwiki_title {
        let encoded_title = encode_uri_component(&wiki_title);
        let extract_url = format!(
            "https://en.wikipedia.org/w/api.php?action=query&prop=extracts&exintro=1&explaintext=1&exsentences=4&redirects=1&titles={encoded_title}&format=json"
        );
        if let Some(extract_val) = send_keyless_json_get(client, &extract_url).await {
            if let Some(extract) = parse_wikipedia_extract_response(&extract_val) {
                return (Some(extract), wikidata_tmdb_id);
            }
        }
    }

    (wikidata_desc, wikidata_tmdb_id)
}

/// Universal keyless Wikidata (`P345` IMDb ID) + Wikipedia Summary API resolver for Movies, Web Series, and Anime.
pub async fn fetch_wikipedia_synopsis(
    client: &reqwest::Client,
    imdb_id: &str,
    title: &str,
    year: &str,
    is_series: bool,
    is_anime: bool,
) -> Option<String> {
    fetch_wikipedia_synopsis_and_tmdb_id(client, imdb_id, title, year, is_series, is_anime)
        .await
        .0
}

fn tvmaze_show_is_animation_type(val: &Value) -> bool {
    val.get("type")
        .and_then(Value::as_str)
        .map(|t| t.trim().eq_ignore_ascii_case("animation"))
        .unwrap_or(false)
}

/// Parses a single TVMaze show JSON object (with optional `_embedded.cast`) into a partial `MediaItem`.
pub fn parse_tvmaze_show_json(val: &Value) -> Option<MediaItem> {
    let mut item = empty_keyless_media_item("tv", false, "TVMaze");
    item.title = val
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    item.overview = val
        .get("summary")
        .and_then(Value::as_str)
        .map(strip_html_tags)
        .unwrap_or_default();
    item.genres = val
        .get("genres")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|g| !g.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    item.runtime = val
        .get("averageRuntime")
        .and_then(Value::as_i64)
        .or_else(|| val.get("runtime").and_then(Value::as_i64))
        .unwrap_or(0) as i32;
    item.release_year = val
        .get("premiered")
        .and_then(Value::as_str)
        .and_then(|s| s.get(..4))
        .filter(|y| y.chars().all(|c| c.is_ascii_digit()))
        .unwrap_or("")
        .to_string();
    item.imdb_id = val
        .get("externals")
        .and_then(|ex| ex.get("imdb"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    item.poster_path = val
        .get("image")
        .and_then(|img| img.get("original").or_else(|| img.get("medium")))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();

    if let Some(cast_arr) = val
        .get("_embedded")
        .and_then(|e| e.get("cast"))
        .and_then(Value::as_array)
    {
        for entry in cast_arr.iter().take(16) {
            let Some(person) = entry.get("person") else {
                continue;
            };
            let name = person
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if name.is_empty() {
                continue;
            }
            let character = entry
                .get("character")
                .and_then(|c| c.get("name"))
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("")
                .to_string();
            let profile_path = person
                .get("image")
                .and_then(|img| img.get("medium").or_else(|| img.get("original")))
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("")
                .to_string();
            let id = person.get("id").and_then(Value::as_i64).unwrap_or(0);
            item.cast.push(CastMember {
                id,
                name: name.to_string(),
                character,
                profile_path,
            });
        }
    }

    let is_anim = tvmaze_show_is_animation_type(val)
        || item
            .genres
            .iter()
            .any(|g| g.eq_ignore_ascii_case("Animation") || g.eq_ignore_ascii_case("Anime"));
    let is_jp = val
        .get("network")
        .and_then(|n| n.get("country"))
        .and_then(|c| c.get("code"))
        .and_then(Value::as_str)
        .map(|c| c.trim().eq_ignore_ascii_case("JP"))
        .unwrap_or(false)
        || val
            .get("webChannel")
            .and_then(|w| w.get("country"))
            .and_then(|c| c.get("code"))
            .and_then(Value::as_str)
            .map(|c| c.trim().eq_ignore_ascii_case("JP"))
            .unwrap_or(false)
        || val
            .get("language")
            .and_then(Value::as_str)
            .map(|l| l.trim().eq_ignore_ascii_case("japanese"))
            .unwrap_or(false);
    item.is_anime = is_anim && is_jp;

    if item.overview.is_empty()
        && item.genres.is_empty()
        && item.runtime <= 0
        && item.cast.is_empty()
        && !item.is_anime
    {
        None
    } else {
        Some(item)
    }
}

/// Groups 1-based `(season_num, ep_num, runtime_secs)` records into contiguous
/// `(season_episode_counts, season_episode_runtimes)` per season.
pub fn assemble_season_episode_data(records: &[(i32, i32, i32)]) -> (Vec<i32>, Vec<Vec<i32>>) {
    let mut by_season: BTreeMap<i32, BTreeMap<i32, i32>> = BTreeMap::new();
    let mut max_season = 0i32;
    for &(s, ep, secs) in records {
        if s < 1 || ep < 1 {
            continue;
        }
        max_season = max_season.max(s);
        let entry = by_season
            .entry(s)
            .or_default()
            .entry(ep)
            .or_insert(0);
        if secs > *entry {
            *entry = secs;
        }
    }
    if max_season <= 0 {
        return (Vec::new(), Vec::new());
    }

    let mut counts = Vec::with_capacity(max_season as usize);
    let mut runtimes = Vec::with_capacity(max_season as usize);
    for s in 1..=max_season {
        if let Some(ep_map) = by_season.get(&s) {
            let max_ep = ep_map.keys().copied().max().unwrap_or(0);
            let mut ep_secs = vec![0i32; max_ep.max(0) as usize];
            for (&ep, &secs) in ep_map {
                if ep >= 1 && (ep as usize) <= ep_secs.len() {
                    ep_secs[(ep - 1) as usize] = secs.max(0);
                }
            }
            counts.push(max_ep.max(0));
            runtimes.push(ep_secs);
        } else {
            counts.push(0);
            runtimes.push(Vec::new());
        }
    }
    (counts, runtimes)
}

/// Parses one season page from IMDb's GraphQL `episodes` response into `(season, episode, seconds)`.
pub fn parse_imdb_episode_runtimes_page(val: &Value) -> Vec<(i32, i32, i32)> {
    let Some(edges) = val
        .get("data")
        .and_then(|d| d.get("title"))
        .and_then(|t| t.get("episodes"))
        .and_then(|e| e.get("episodes"))
        .and_then(|e| e.get("edges"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };

    let mut out = Vec::with_capacity(edges.len());
    for edge in edges {
        let Some(node) = edge.get("node") else {
            continue;
        };
        let ep_info = node.get("series").and_then(|s| s.get("episodeNumber"));
        let s_num = ep_info
            .and_then(|e| e.get("seasonNumber"))
            .and_then(Value::as_i64)
            .unwrap_or(0) as i32;
        let ep_num = ep_info
            .and_then(|e| e.get("episodeNumber"))
            .and_then(Value::as_i64)
            .unwrap_or(0) as i32;
        let secs = node
            .get("runtime")
            .and_then(|r| r.get("seconds"))
            .and_then(Value::as_i64)
            .unwrap_or(0) as i32;
        if s_num >= 1 && ep_num >= 1 {
            out.push((s_num, ep_num, secs.max(0)));
        }
    }
    out
}

/// Extracts series-level `title.runtime.seconds` from an IMDb GraphQL payload.
pub fn parse_imdb_graphql_series_runtime_seconds(val: &Value) -> i32 {
    val.get("data")
        .and_then(|d| d.get("title"))
        .and_then(|t| t.get("runtime"))
        .and_then(|r| r.get("seconds"))
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0) as i32
}

fn value_as_pos_i32(v: &Value) -> i32 {
    if let Some(n) = v.as_i64() {
        return n.max(0) as i32;
    }
    if let Some(s) = v.as_str() {
        return s.trim().parse::<i32>().unwrap_or(0).max(0);
    }
    0
}

fn parse_compact_duration_minutes(raw: &str) -> i32 {
    let by_words = parse_jikan_duration_minutes(raw);
    if by_words > 0 {
        return by_words;
    }
    let s = raw.trim().to_ascii_lowercase();
    if s.is_empty() {
        return 0;
    }
    if let Ok(n) = s.parse::<i32>() {
        return n.max(0);
    }
    let mut total = 0i32;
    let mut num_buf = String::new();
    for ch in s.chars() {
        if ch.is_ascii_digit() {
            num_buf.push(ch);
        } else if !num_buf.is_empty() {
            let n = num_buf.parse::<i32>().unwrap_or(0);
            num_buf.clear();
            match ch {
                'h' => total = total.saturating_add(n.saturating_mul(60)),
                'm' => total = total.saturating_add(n),
                _ => {}
            }
        }
    }
    if !num_buf.is_empty() && total == 0 {
        total = num_buf.parse::<i32>().unwrap_or(0);
    }
    total.max(0)
}

/// Parses IMDb's `/title/{id}/episodes/?season={s}` HTML `__NEXT_DATA__` JSON into `(season, episode, seconds)`.
pub fn parse_imdb_episodes_next_data_html(html: &str, default_season: i32) -> Vec<(i32, i32, i32)> {
    let Some(marker) = html.find("id=\"__NEXT_DATA__\"") else {
        return Vec::new();
    };
    let after_marker = &html[marker..];
    let Some(gt_idx) = after_marker.find('>') else {
        return Vec::new();
    };
    let json_start = &after_marker[gt_idx + 1..];
    let Some(end_idx) = json_start.find("</script>") else {
        return Vec::new();
    };
    let Ok(val) = serde_json::from_str::<Value>(json_start[..end_idx].trim()) else {
        return Vec::new();
    };

    let content_data = val
        .get("props")
        .and_then(|p| p.get("pageProps"))
        .and_then(|p| p.get("contentData"));
    let entity_runtime_secs = content_data
        .and_then(|c| c.get("entityMetadata"))
        .and_then(|m| m.get("runtime"))
        .and_then(|r| r.get("seconds"))
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0) as i32;

    let Some(items) = content_data
        .and_then(|c| c.get("section"))
        .and_then(|s| s.get("episodes"))
        .and_then(|e| e.get("items"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };

    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let ep_num = item
            .get("episode")
            .or_else(|| item.get("episodeNumber"))
            .map(value_as_pos_i32)
            .unwrap_or(0);
        if ep_num < 1 {
            continue;
        }
        let s_num = item
            .get("season")
            .or_else(|| item.get("seasonNumber"))
            .map(value_as_pos_i32)
            .filter(|&s| s >= 1)
            .unwrap_or(default_season.max(1));

        let mut secs = 0i32;
        if let Some(rt) = item.get("runtime") {
            if let Some(s) = rt.get("seconds").and_then(Value::as_i64) {
                secs = s.max(0) as i32;
            } else if let Some(n) = rt.as_i64() {
                secs = if n >= 300 {
                    n as i32
                } else if n > 0 {
                    (n * 60) as i32
                } else {
                    0
                };
            } else if let Some(s) = rt.as_str() {
                let mins = parse_compact_duration_minutes(s);
                if mins > 0 {
                    secs = mins.saturating_mul(60);
                }
            } else if let Some(plain) = rt
                .get("displayableProperty")
                .and_then(|d| d.get("value"))
                .and_then(|v| v.get("plainText"))
                .and_then(Value::as_str)
            {
                let mins = parse_compact_duration_minutes(plain);
                if mins > 0 {
                    secs = mins.saturating_mul(60);
                }
            }
        }
        if secs <= 0 {
            if let Some(s) = item.get("runtimeSeconds").and_then(Value::as_i64) {
                secs = s.max(0) as i32;
            }
        }
        if secs <= 0 && entity_runtime_secs > 0 {
            secs = entity_runtime_secs;
        }
        out.push((s_num, ep_num, secs.max(0)));
    }
    out
}

async fn send_imdb_graphql_season_query(
    client: &reqwest::Client,
    query: &str,
    imdb_id: &str,
    season: i32,
) -> Option<(Vec<(i32, i32, i32)>, i32, bool)> {
    let body = serde_json::json!({
        "query": query,
        "variables": {
            "id": imdb_id,
            "season": season.to_string()
        }
    });
    let resp = client
        .post("https://caching.graphql.imdb.com/")
        .header(CONTENT_TYPE, "application/json")
        .header(ACCEPT, "application/json")
        .header("x-imdb-client-name", "imdb-web-next")
        .header(USER_AGENT, KEYLESS_API_USER_AGENT)
        .json(&body)
        .timeout(Duration::from_secs(6))
        .send()
        .await
        .ok()?;
    let status = resp.status();
    if !status.is_success() {
        eprintln!("[CineVault][IMDb GraphQL] HTTP {status} for {imdb_id} season {season}");
        return None;
    }
    let val: Value = resp.json().await.ok()?;
    let has_errors = val
        .get("errors")
        .and_then(Value::as_array)
        .is_some_and(|errs| !errs.is_empty());
    if has_errors {
        eprintln!(
            "[CineVault][IMDb GraphQL] errors for {imdb_id} season {season}: {}",
            val.get("errors").unwrap_or(&Value::Null)
        );
    }
    let series_secs = parse_imdb_graphql_series_runtime_seconds(&val);
    let mut rows = parse_imdb_episode_runtimes_page(&val);
    if series_secs > 0 {
        for (_, _, secs) in &mut rows {
            if *secs <= 0 {
                *secs = series_secs;
            }
        }
    }
    Some((rows, series_secs, has_errors))
}

async fn fetch_imdb_episodes_next_data_page(
    client: &reqwest::Client,
    imdb_id: &str,
    season: i32,
) -> Option<Vec<(i32, i32, i32)>> {
    let url = format!("https://www.imdb.com/title/{imdb_id}/episodes/?season={season}");
    let resp = client
        .get(&url)
        .header(USER_AGENT, DESKTOP_USER_AGENT)
        .header(ACCEPT_LANGUAGE, "en-US,en;q=0.9")
        .timeout(Duration::from_secs(7))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let html = resp.text().await.ok()?;
    Some(parse_imdb_episodes_next_data_html(&html, season))
}

async fn fetch_imdb_graphql_season_page(
    client: &reqwest::Client,
    imdb_id: &str,
    season: i32,
) -> Option<Vec<(i32, i32, i32)>> {
    const QUERY_INCLUDE_SEASONS: &str = "query($id: ID!, $season: String!) { title(id: $id) { runtime { seconds } episodes { episodes(first: 250, filter: { includeSeasons: [$season] }) { edges { node { series { episodeNumber { seasonNumber episodeNumber } } runtime { seconds } } } } } } }";
    const QUERY_LEGACY_SEASON: &str = "query($id: ID!, $season: String!) { title(id: $id) { runtime { seconds } episodes { episodes(first: 250, filter: { season: $season }) { edges { node { series { episodeNumber { seasonNumber episodeNumber } } runtime { seconds } } } } } } }";

    let mut fallback_rows: Vec<(i32, i32, i32)> = Vec::new();
    let mut saw_positive = false;

    if let Some((rows, _, has_errors)) =
        send_imdb_graphql_season_query(client, QUERY_INCLUDE_SEASONS, imdb_id, season).await
    {
        if !rows.is_empty() && rows.iter().any(|&(_, _, s)| s > 0) {
            return Some(rows);
        }
        if !rows.is_empty() {
            fallback_rows = rows;
        }
        if has_errors || fallback_rows.is_empty() {
            if let Some((legacy_rows, _, _)) =
                send_imdb_graphql_season_query(client, QUERY_LEGACY_SEASON, imdb_id, season).await
            {
                if !legacy_rows.is_empty() && legacy_rows.iter().any(|&(_, _, s)| s > 0) {
                    return Some(legacy_rows);
                }
                if fallback_rows.is_empty() && !legacy_rows.is_empty() {
                    fallback_rows = legacy_rows;
                }
            }
        }
    } else if let Some((legacy_rows, _, _)) =
        send_imdb_graphql_season_query(client, QUERY_LEGACY_SEASON, imdb_id, season).await
    {
        if !legacy_rows.is_empty() && legacy_rows.iter().any(|&(_, _, s)| s > 0) {
            return Some(legacy_rows);
        }
        if !legacy_rows.is_empty() {
            fallback_rows = legacy_rows;
        }
    }

    if let Some(next_rows) = fetch_imdb_episodes_next_data_page(client, imdb_id, season).await {
        if next_rows.iter().any(|&(_, _, s)| s > 0) {
            saw_positive = true;
        }
        if saw_positive || (fallback_rows.is_empty() && !next_rows.is_empty()) {
            return Some(next_rows);
        }
    }

    if fallback_rows.is_empty() {
        None
    } else {
        Some(fallback_rows)
    }
}

/// Fetches exact per-season, per-episode runtimes (seconds) from IMDb's GraphQL endpoint.
pub async fn fetch_imdb_episode_runtimes(
    client: &reqwest::Client,
    imdb_id: &str,
    max_seasons_hint: i32,
) -> Option<(Vec<i32>, Vec<Vec<i32>>)> {
    let clean_id = imdb_id.trim();
    if !clean_id.starts_with("tt") {
        return None;
    }
    let season_limit = if max_seasons_hint > 0 {
        max_seasons_hint.min(25)
    } else {
        25
    };

    let mut all_records: Vec<(i32, i32, i32)> = Vec::new();
    let s1 = fetch_imdb_graphql_season_page(client, clean_id, 1).await?;
    if s1.is_empty() && max_seasons_hint <= 0 {
        return None;
    }
    all_records.extend(s1);

    if season_limit > 1 {
        if max_seasons_hint > 0 {
            for chunk_start in (2..=season_limit).step_by(4) {
                let chunk_end = (chunk_start + 3).min(season_limit);
                let mut set = tokio::task::JoinSet::new();
                for s in chunk_start..=chunk_end {
                    let c = client.clone();
                    let id = clean_id.to_string();
                    set.spawn(async move { fetch_imdb_graphql_season_page(&c, &id, s).await });
                }
                while let Some(res) = set.join_next().await {
                    if let Ok(Some(rows)) = res {
                        all_records.extend(rows);
                    }
                }
            }
        } else {
            for s in 2..=season_limit {
                match fetch_imdb_graphql_season_page(client, clean_id, s).await {
                    Some(rows) if !rows.is_empty() => all_records.extend(rows),
                    _ => break,
                }
            }
        }
    }

    let (counts, runtimes) = assemble_season_episode_data(&all_records);
    let has_any_positive = runtimes.iter().flatten().any(|&sec| sec > 0);
    if counts.is_empty() || !has_any_positive {
        None
    } else {
        Some((counts, runtimes))
    }
}

/// Parses TVMaze `/shows/{id}/episodes` into `(season_episode_counts, season_episode_runtimes)`.
pub fn parse_tvmaze_episodes_runtimes_json(episodes_val: &Value) -> (Vec<i32>, Vec<Vec<i32>>) {
    let Some(arr) = episodes_val.as_array() else {
        return (Vec::new(), Vec::new());
    };
    let mut records = Vec::with_capacity(arr.len());
    for ep in arr {
        let s_num = ep.get("season").and_then(Value::as_i64).unwrap_or(0) as i32;
        let ep_num = ep.get("number").and_then(Value::as_i64).unwrap_or(0) as i32;
        let mins = ep.get("runtime").and_then(Value::as_i64).unwrap_or(0).max(0) as i32;
        if s_num >= 1 && ep_num >= 1 {
            records.push((s_num, ep_num, mins.saturating_mul(60)));
        }
    }
    assemble_season_episode_data(&records)
}

/// Parses OMDb `Runtime` strings such as `"47 min"` or `"1 h 12 min"` into minutes.
pub fn parse_omdb_runtime_minutes(raw: &str) -> i32 {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("N/A") {
        return 0;
    }
    if trimmed.to_ascii_lowercase().contains('h') {
        return parse_jikan_duration_minutes(trimmed);
    }
    trimmed
        .split_whitespace()
        .next()
        .and_then(|n| n.parse::<i32>().ok())
        .unwrap_or(0)
        .max(0)
}

/// Parses OMDb `&Season={s}` response JSON into `(episode_number, runtime_seconds)` tuples.
pub fn parse_omdb_season_episodes(val: &Value) -> Vec<(i32, i32)> {
    let ok = val
        .get("Response")
        .and_then(Value::as_str)
        .map(|s| s.eq_ignore_ascii_case("True"))
        .unwrap_or(false);
    if !ok {
        return Vec::new();
    }
    let Some(arr) = val.get("Episodes").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(arr.len());
    for ep in arr {
        let ep_num = ep
            .get("Episode")
            .and_then(Value::as_str)
            .and_then(|s| s.trim().parse::<i32>().ok())
            .unwrap_or(0);
        if ep_num < 1 {
            continue;
        }
        let mins = ep
            .get("Runtime")
            .and_then(Value::as_str)
            .map(parse_omdb_runtime_minutes)
            .unwrap_or(0);
        out.push((ep_num, mins.saturating_mul(60)));
    }
    out
}

/// Fetches per-episode runtimes via OMDb `&Season={s}` when an `OMDB_API_KEY` is configured.
pub async fn fetch_omdb_episode_runtimes(
    client: &reqwest::Client,
    omdb_api_key: &str,
    imdb_id: &str,
    season_count: i32,
) -> Option<(Vec<i32>, Vec<Vec<i32>>)> {
    let key = omdb_api_key.trim();
    let clean_id = imdb_id.trim();
    if key.is_empty() || !clean_id.starts_with("tt") {
        return None;
    }
    let limit = if season_count > 0 {
        season_count.min(25)
    } else {
        10
    };
    let mut records = Vec::new();
    for s in 1..=limit {
        let resp = send_with_retry(|| {
            client
                .get(OMDB_BASE_URL)
                .query(&[("apikey", key), ("i", clean_id), ("Season", &s.to_string())])
        })
        .await
        .ok()?;
        if !resp.status().is_success() {
            break;
        }
        let Ok(val) = resp.json::<Value>().await else {
            break;
        };
        let eps = parse_omdb_season_episodes(&val);
        if eps.is_empty() {
            if season_count <= 0 {
                break;
            }
            continue;
        }
        for (ep_num, secs) in eps {
            records.push((s, ep_num, secs));
        }
    }
    let (counts, runtimes) = assemble_season_episode_data(&records);
    let has_any = runtimes.iter().flatten().any(|&sec| sec > 0);
    if counts.is_empty() || !has_any {
        None
    } else {
        Some((counts, runtimes))
    }
}

/// Parses TVMaze `/shows/{id}/seasons` (and optional `/shows/{id}/episodes` fallback)
/// into an ordered `Vec<i32>` of episode counts per season (`[s1_eps, s2_eps, ...]`).
pub fn parse_tvmaze_seasons_json(seasons_val: &Value, episodes_val: Option<&Value>) -> Vec<i32> {
    let Some(seasons_arr) = seasons_val.as_array() else {
        return Vec::new();
    };
    let mut episode_counts_by_num: HashMap<i64, i32> = HashMap::new();
    if let Some(arr) = episodes_val.and_then(Value::as_array) {
        for ep in arr {
            let s_num = ep.get("season").and_then(Value::as_i64).unwrap_or(0);
            if s_num >= 1 {
                *episode_counts_by_num.entry(s_num).or_insert(0) += 1;
            }
        }
    }
    let mut rows: Vec<(i64, i32)> = Vec::new();
    for season in seasons_arr {
        let num = season.get("number").and_then(Value::as_i64).unwrap_or(0);
        if num < 1 {
            continue;
        }
        let order = season
            .get("episodeOrder")
            .and_then(Value::as_i64)
            .map(|n| n as i32)
            .filter(|&n| n > 0)
            .or_else(|| episode_counts_by_num.get(&num).copied().filter(|&n| n > 0))
            .unwrap_or(0);
        if order > 0 {
            rows.push((num, order));
        }
    }
    rows.sort_by_key(|(num, _)| *num);
    rows.into_iter().map(|(_, count)| count).collect()
}

async fn populate_tvmaze_seasons(client: &reqwest::Client, show_id: i64, item: &mut MediaItem) {
    if show_id <= 0 {
        return;
    }
    let seasons_url = format!("https://api.tvmaze.com/shows/{show_id}/seasons");
    let ep_url = format!("https://api.tvmaze.com/shows/{show_id}/episodes");
    let c_ep = client.clone();
    let ep_task = tokio::spawn(async move { send_keyless_json_get(&c_ep, &ep_url).await });
    let seasons_opt = send_keyless_json_get(client, &seasons_url).await;
    let episodes_opt = ep_task.await.ok().flatten();

    let (ep_counts, mut ep_runtimes) = episodes_opt
        .as_ref()
        .map(parse_tvmaze_episodes_runtimes_json)
        .unwrap_or_default();

    let mut counts = seasons_opt
        .as_ref()
        .map(|s| parse_tvmaze_seasons_json(s, episodes_opt.as_ref()))
        .unwrap_or_default();

    if counts.is_empty() && !ep_counts.is_empty() {
        counts = ep_counts;
    } else if !counts.is_empty() && !ep_runtimes.is_empty() {
        if ep_runtimes.len() < counts.len() {
            ep_runtimes.resize(counts.len(), Vec::new());
        }
        for (idx, &target_len) in counts.iter().enumerate() {
            let target_usize = target_len.max(0) as usize;
            if ep_runtimes[idx].len() < target_usize {
                ep_runtimes[idx].resize(target_usize, 0);
            }
        }
    }

    if !counts.is_empty() {
        item.total_seasons = counts.len() as i32;
        item.total_episodes = counts.iter().copied().sum();
        item.season_episode_counts = counts;
    }
    if !ep_runtimes.is_empty() {
        // TVMaze returns broadcast time-slot lengths (60 or 30 min) for network TV (`network != null`).
        // Keep them attached as a last resort; `media_service` prefers commercial-free IMDb/OMDb/TMDB/Jikan/Wikidata first.
        if item.runtime <= 0 {
            let mut sum = 0i64;
            let mut n = 0i64;
            for &sec in ep_runtimes.iter().flatten() {
                if sec > 0 {
                    sum += sec as i64;
                    n += 1;
                }
            }
            if n > 0 {
                item.runtime = ((sum / n + 30) / 60).max(1) as i32;
            }
        }
        item.season_episode_runtimes = ep_runtimes;
    }
}

/// Keyless TVMaze lookup for Web Series (`media_type == "tv"`), also reporting whether
/// TVMaze classified the show's `type` as `"Animation"`.
pub async fn fetch_tvmaze_details_with_animation_flag(
    client: &reqwest::Client,
    imdb_id: &str,
    title: &str,
) -> Option<(MediaItem, bool)> {
    let clean_imdb = imdb_id.trim();
    if clean_imdb.starts_with("tt") {
        let lookup_url = format!(
            "https://api.tvmaze.com/lookup/shows?imdb={}",
            encode_uri_component(clean_imdb)
        );
        if let Some(lookup_val) = send_keyless_json_get(client, &lookup_url).await {
            let show_id = lookup_val.get("id").and_then(Value::as_i64).unwrap_or(0);
            let lookup_is_anim_type = tvmaze_show_is_animation_type(&lookup_val);
            if show_id > 0 && lookup_val.get("_embedded").is_none() {
                let embed_url = format!("https://api.tvmaze.com/shows/{show_id}?embed=cast");
                if let Some(full_val) = send_keyless_json_get(client, &embed_url).await {
                    let is_anim_type =
                        tvmaze_show_is_animation_type(&full_val) || lookup_is_anim_type;
                    if let Some(mut parsed) = parse_tvmaze_show_json(&full_val) {
                        populate_tvmaze_seasons(client, show_id, &mut parsed).await;
                        return Some((parsed, is_anim_type));
                    }
                }
            }
            if let Some(mut parsed) = parse_tvmaze_show_json(&lookup_val) {
                populate_tvmaze_seasons(client, show_id, &mut parsed).await;
                return Some((parsed, lookup_is_anim_type));
            }
        }
    }

    let clean_title = title.trim();
    if !clean_title.is_empty() {
        let search_url = format!(
            "https://api.tvmaze.com/singlesearch/shows?q={}&embed=cast",
            encode_uri_component(clean_title)
        );
        if let Some(val) = send_keyless_json_get(client, &search_url).await {
            let show_id = val.get("id").and_then(Value::as_i64).unwrap_or(0);
            let is_anim_type = tvmaze_show_is_animation_type(&val);
            if let Some(mut parsed) = parse_tvmaze_show_json(&val) {
                populate_tvmaze_seasons(client, show_id, &mut parsed).await;
                return Some((parsed, is_anim_type));
            }
        }
    }

    None
}

/// Keyless TVMaze lookup for Web Series (`media_type == "tv"`).
pub async fn fetch_tvmaze_details(
    client: &reqwest::Client,
    imdb_id: &str,
    title: &str,
) -> Option<MediaItem> {
    fetch_tvmaze_details_with_animation_flag(client, imdb_id, title)
        .await
        .map(|(item, _)| item)
}

/// Parses an AniList GraphQL `Media.bannerImage` payload into a clean HTTPS/HTTP URL.
pub fn parse_anilist_banner_response(val: &Value) -> Option<String> {
    let url = val
        .get("data")
        .and_then(|d| d.get("Media"))
        .and_then(|m| m.get("bannerImage"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| s.starts_with("http://") || s.starts_with("https://"))?;
    Some(url.to_string())
}

/// Keyless AniList GraphQL lookup fetching a widescreen `bannerImage` URL for trending anime.
pub async fn fetch_anilist_banner(http: &reqwest::Client, title: &str) -> Option<String> {
    let clean_title = title.trim();
    if clean_title.is_empty() {
        return None;
    }
    const QUERY: &str = "query ($search: String) { Media(search: $search, type: ANIME) { bannerImage } }";
    let body = serde_json::json!({
        "query": QUERY,
        "variables": { "search": clean_title }
    });
    let resp = http
        .post("https://graphql.anilist.co")
        .header("Accept", "application/json")
        .header("Content-Type", "application/json")
        .json(&body)
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let val: Value = resp.json().await.ok()?;
    parse_anilist_banner_response(&val)
}

fn parse_jikan_anime_entry(entry: &Value) -> MediaItem {
    let entry_type = entry
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let media_type = if entry_type.eq_ignore_ascii_case("movie") {
        "movie"
    } else {
        "tv"
    };

    let mut item = empty_keyless_media_item(media_type, true, "Jikan");
    item.title = entry
        .get("title_english")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| entry.get("title").and_then(Value::as_str))
        .unwrap_or("")
        .trim()
        .to_string();
    item.overview = entry
        .get("synopsis")
        .and_then(Value::as_str)
        .map(clean_jikan_synopsis)
        .unwrap_or_default();
    item.genres = entry
        .get("genres")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|g| g.get("name").and_then(Value::as_str))
                .map(str::trim)
                .filter(|g| !g.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    item.total_episodes = entry
        .get("episodes")
        .and_then(Value::as_i64)
        .unwrap_or(0) as i32;
    if item.media_type == "tv" && item.total_episodes > 0 {
        item.total_seasons = 1;
        item.season_episode_counts = vec![item.total_episodes];
    }
    item.runtime = entry
        .get("duration")
        .and_then(Value::as_str)
        .map(parse_jikan_duration_minutes)
        .unwrap_or(0);
    if item.media_type == "tv" && item.total_episodes > 0 && item.runtime > 0 {
        item.season_episode_runtimes = vec![vec![item.runtime * 60; item.total_episodes as usize]];
    }
    item.release_year = entry
        .get("year")
        .and_then(Value::as_i64)
        .or_else(|| {
            entry
                .get("aired")
                .and_then(|a| a.get("prop"))
                .and_then(|p| p.get("from"))
                .and_then(|f| f.get("year"))
                .and_then(Value::as_i64)
        })
        .map(|y| y.to_string())
        .unwrap_or_default();
    item.poster_path = entry
        .get("images")
        .and_then(|img| img.get("jpg"))
        .and_then(|jpg| {
            jpg.get("large_image_url")
                .or_else(|| jpg.get("image_url"))
        })
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    item
}

/// Parses Jikan v4 `/anime` search JSON and picks the best matching anime entry.
pub fn parse_jikan_anime_search_response(
    val: &Value,
    target_title: &str,
    target_year: &str,
) -> Option<MediaItem> {
    parse_jikan_anime_search_entry_with_id(val, target_title, target_year).map(|(_, item)| item)
}

fn parse_jikan_anime_search_entry_with_id(
    val: &Value,
    target_title: &str,
    target_year: &str,
) -> Option<(i64, MediaItem)> {
    let data = val.get("data")?.as_array()?;
    if data.is_empty() {
        return None;
    }

    let target_norm = normalize_title_for_match(target_title);
    let target_year_clean = target_year.trim();
    let mut best_idx: Option<(i32, usize)> = None;

    for (idx, entry) in data.iter().enumerate() {
        let main_title = entry.get("title").and_then(Value::as_str).unwrap_or("");
        let en_title = entry
            .get("title_english")
            .and_then(Value::as_str)
            .unwrap_or("");
        let main_norm = normalize_title_for_match(main_title);
        let en_norm = normalize_title_for_match(en_title);

        let entry_year = entry
            .get("year")
            .and_then(Value::as_i64)
            .or_else(|| {
                entry
                    .get("aired")
                    .and_then(|a| a.get("prop"))
                    .and_then(|p| p.get("from"))
                    .and_then(|f| f.get("year"))
                    .and_then(Value::as_i64)
            })
            .map(|y| y.to_string())
            .unwrap_or_default();

        let mut score = -(idx as i32);
        if !target_norm.is_empty() && (main_norm == target_norm || en_norm == target_norm) {
            score += 100;
        } else if !target_norm.is_empty()
            && (main_norm.contains(&target_norm)
                || en_norm.contains(&target_norm)
                || target_norm.contains(&main_norm)
                || (!en_norm.is_empty() && target_norm.contains(&en_norm)))
        {
            score += 45;
        }
        if !target_year_clean.is_empty() && entry_year == target_year_clean {
            score += 30;
        }
        if entry
            .get("synopsis")
            .and_then(Value::as_str)
            .map(|s| !clean_jikan_synopsis(s).is_empty())
            .unwrap_or(false)
        {
            score += 10;
        }

        if best_idx.as_ref().is_none_or(|(best_s, _)| score > *best_s) {
            best_idx = Some((score, idx));
        }
    }

    let (_, idx) = best_idx?;
    let raw_entry = &data[idx];
    let mal_id = raw_entry.get("mal_id").and_then(Value::as_i64).unwrap_or(0);
    let item = parse_jikan_anime_entry(raw_entry);

    if item.overview.is_empty()
        && item.genres.is_empty()
        && item.total_episodes <= 0
        && item.runtime <= 0
    {
        None
    } else {
        Some((mal_id, item))
    }
}

/// Extracts `(prequel_mal_id, sequel_mal_id)` for `"anime"` entries from Jikan `/anime/{id}/relations`.
pub fn parse_jikan_relations_sequel_prequel(val: &Value) -> (Option<i64>, Option<i64>) {
    let Some(data) = val.get("data").and_then(Value::as_array) else {
        return (None, None);
    };
    let mut prequel = None;
    let mut sequel = None;
    for rel in data {
        let kind = rel.get("relation").and_then(Value::as_str).unwrap_or("").trim();
        let target = if kind.eq_ignore_ascii_case("Prequel") {
            &mut prequel
        } else if kind.eq_ignore_ascii_case("Sequel") {
            &mut sequel
        } else {
            continue;
        };
        if target.is_none() {
            if let Some(entries) = rel.get("entry").and_then(Value::as_array) {
                *target = entries.iter().find_map(|e| {
                    let is_anime = e
                        .get("type")
                        .and_then(Value::as_str)
                        .map(|t| t.eq_ignore_ascii_case("anime"))
                        .unwrap_or(false);
                    let id = e.get("mal_id").and_then(Value::as_i64).unwrap_or(0);
                    (is_anime && id > 0).then_some(id)
                });
            }
        }
    }
    (prequel, sequel)
}

/// Parses Jikan v4 `/anime` paginated list response into `(items, total_pages)`.
pub fn parse_jikan_anime_list_response(val: &Value) -> (Vec<MediaItem>, u32) {
    let Some(data) = val.get("data").and_then(Value::as_array) else {
        return (Vec::new(), 1);
    };
    let total_pages = val
        .get("pagination")
        .and_then(|p| p.get("last_visible_page"))
        .and_then(Value::as_u64)
        .unwrap_or(1)
        .max(1) as u32;
    let mut items = Vec::with_capacity(data.len());
    for entry in data {
        let item = parse_jikan_anime_entry(entry);
        if !item.title.is_empty() && !item.poster_path.is_empty() {
            items.push(item);
        }
    }
    (items, total_pages)
}

/// Keyless Jikan (MyAnimeList) genre discovery endpoint for Anime.
pub async fn fetch_jikan_discover_by_genre(
    client: &reqwest::Client,
    mal_id: u32,
    page: u32,
) -> Result<PaginatedResults, String> {
    let page_num = page.max(1);
    let url = format!(
        "https://api.jikan.moe/v4/anime?genres={mal_id}&order_by=popularity&sort=asc&limit=24&page={page_num}"
    );
    let resp = send_with_retry(|| {
        client
            .get(&url)
            .header(USER_AGENT, KEYLESS_API_USER_AGENT)
            .header(ACCEPT, "application/json")
    })
    .await?;
    if !resp.status().is_success() {
        return Err(format!("Jikan API HTTP {}", resp.status().as_u16()));
    }
    let val: Value = resp
        .json()
        .await
        .map_err(|e| format!("Failed parsing Jikan JSON: {e}"))?;
    let (items, total_pages) = parse_jikan_anime_list_response(&val);
    Ok(PaginatedResults {
        items,
        page: page_num,
        total_pages,
    })
}

/// Keyless Jikan search for Anime queries (optionally filtered by MAL genre ID).
pub async fn fetch_jikan_search(
    client: &reqwest::Client,
    query: &str,
    mal_id: Option<u32>,
) -> Result<Vec<MediaItem>, String> {
    let clean = query.trim();
    if clean.is_empty() {
        return Ok(Vec::new());
    }
    let mut url = format!(
        "https://api.jikan.moe/v4/anime?q={}&limit=12",
        encode_uri_component(clean)
    );
    if let Some(id) = mal_id {
        url.push_str(&format!("&genres={id}"));
    }
    let resp = send_with_retry(|| {
        client
            .get(&url)
            .header(USER_AGENT, KEYLESS_API_USER_AGENT)
            .header(ACCEPT, "application/json")
    })
    .await?;
    if !resp.status().is_success() {
        return Err(format!("Jikan search HTTP {}", resp.status().as_u16()));
    }
    let val: Value = resp
        .json()
        .await
        .map_err(|e| format!("Failed parsing Jikan search JSON: {e}"))?;
    let (items, _) = parse_jikan_anime_list_response(&val);
    Ok(items)
}

/// Returns `true` if a Jikan `/v4/anime?q=...&limit=5` response contains an exact
/// normalized `title` or `title_english` match (and matching `release_year` when both
/// are non-empty).
pub fn parse_jikan_exact_anime_match(val: &Value, target_title: &str, target_year: &str) -> bool {
    let target_norm = normalize_title_for_match(target_title);
    if target_norm.is_empty() {
        return false;
    }
    let Some(data) = val.get("data").and_then(Value::as_array) else {
        return false;
    };
    let target_year_clean = target_year.trim();

    for entry in data {
        let main_norm = entry
            .get("title")
            .and_then(Value::as_str)
            .map(normalize_title_for_match)
            .unwrap_or_default();
        let en_norm = entry
            .get("title_english")
            .and_then(Value::as_str)
            .map(normalize_title_for_match)
            .unwrap_or_default();

        if main_norm != target_norm && en_norm != target_norm {
            continue;
        }

        let entry_year = entry
            .get("year")
            .and_then(Value::as_i64)
            .or_else(|| {
                entry
                    .get("aired")
                    .and_then(|a| a.get("prop"))
                    .and_then(|p| p.get("from"))
                    .and_then(|f| f.get("year"))
                    .and_then(Value::as_i64)
            })
            .map(|y| y.to_string())
            .unwrap_or_default();

        if !target_year_clean.is_empty()
            && !entry_year.is_empty()
            && entry_year != target_year_clean
        {
            continue;
        }
        return true;
    }

    false
}

/// Verifies against Jikan `/v4/anime?q={title}&limit=5` accepting only an exact
/// normalized `title` or `title_english` match (and matching `release_year` if both
/// are non-empty).
pub async fn verify_jikan_exact_anime_match(
    client: &reqwest::Client,
    title: &str,
    year: &str,
) -> bool {
    let clean_title = title.trim();
    if clean_title.is_empty() {
        return false;
    }
    let url = format!(
        "https://api.jikan.moe/v4/anime?q={}&limit=5",
        encode_uri_component(clean_title)
    );
    let Some(val) = send_keyless_json_get(client, &url).await else {
        return false;
    };
    parse_jikan_exact_anime_match(&val, clean_title, year)
}

/// Keyless Jikan (MyAnimeList) lookup for Anime (`is_anime == true`), walking sequel/prequel
/// `TV` / `ONA` relations to build multi-season episode counts when available.
pub async fn fetch_jikan_anime_details(
    client: &reqwest::Client,
    title: &str,
    year: &str,
) -> Option<MediaItem> {
    let clean_title = title.trim();
    if clean_title.is_empty() {
        return None;
    }
    let url = format!(
        "https://api.jikan.moe/v4/anime?q={}&limit=5",
        encode_uri_component(clean_title)
    );
    let val = send_keyless_json_get(client, &url).await?;
    let (mal_id, mut item) = parse_jikan_anime_search_entry_with_id(&val, clean_title, year)?;
    if item.media_type != "tv" || mal_id <= 0 {
        return Some(item);
    }

    let mut visited = HashSet::new();
    visited.insert(mal_id);
    let mut seasons: VecDeque<(i32, i32)> = VecDeque::new();
    if item.total_episodes > 0 {
        seasons.push_back((item.total_episodes, item.runtime));
    }

    let root_rel_url = format!("https://api.jikan.moe/v4/anime/{mal_id}/relations");
    if let Some(root_rel) = send_keyless_json_get(client, &root_rel_url).await {
        let (mut next_prequel, mut next_sequel) = parse_jikan_relations_sequel_prequel(&root_rel);
        let mut hops = 0usize;

        while let Some(preq_id) = next_prequel {
            if hops >= 6 || !visited.insert(preq_id) {
                break;
            }
            hops += 1;
            let detail_url = format!("https://api.jikan.moe/v4/anime/{preq_id}");
            let Some(detail_val) = send_keyless_json_get(client, &detail_url).await else {
                break;
            };
            let Some(data) = detail_val.get("data") else {
                break;
            };
            let entry_type = data.get("type").and_then(Value::as_str).unwrap_or("").trim();
            let eps = data.get("episodes").and_then(Value::as_i64).unwrap_or(0) as i32;
            let mins = data
                .get("duration")
                .and_then(Value::as_str)
                .map(parse_jikan_duration_minutes)
                .unwrap_or(0);
            if matches!(entry_type.to_ascii_uppercase().as_str(), "TV" | "ONA") && eps > 0 {
                let effective_mins = if mins > 0 { mins } else { item.runtime };
                seasons.push_front((eps, effective_mins));
            }
            let rel_url = format!("https://api.jikan.moe/v4/anime/{preq_id}/relations");
            next_prequel = send_keyless_json_get(client, &rel_url)
                .await
                .and_then(|v| parse_jikan_relations_sequel_prequel(&v).0);
        }

        while let Some(seq_id) = next_sequel {
            if hops >= 6 || !visited.insert(seq_id) {
                break;
            }
            hops += 1;
            let detail_url = format!("https://api.jikan.moe/v4/anime/{seq_id}");
            let Some(detail_val) = send_keyless_json_get(client, &detail_url).await else {
                break;
            };
            let Some(data) = detail_val.get("data") else {
                break;
            };
            let entry_type = data.get("type").and_then(Value::as_str).unwrap_or("").trim();
            let eps = data.get("episodes").and_then(Value::as_i64).unwrap_or(0) as i32;
            let mins = data
                .get("duration")
                .and_then(Value::as_str)
                .map(parse_jikan_duration_minutes)
                .unwrap_or(0);
            if matches!(entry_type.to_ascii_uppercase().as_str(), "TV" | "ONA") && eps > 0 {
                let effective_mins = if mins > 0 { mins } else { item.runtime };
                seasons.push_back((eps, effective_mins));
            }
            let rel_url = format!("https://api.jikan.moe/v4/anime/{seq_id}/relations");
            next_sequel = send_keyless_json_get(client, &rel_url)
                .await
                .and_then(|v| parse_jikan_relations_sequel_prequel(&v).1);
        }
    }

    let season_pairs: Vec<(i32, i32)> = seasons.into_iter().collect();
    if !season_pairs.is_empty() {
        let counts: Vec<i32> = season_pairs.iter().map(|&(eps, _)| eps).collect();
        let has_any_mins = season_pairs.iter().any(|&(_, mins)| mins > 0);
        item.total_seasons = counts.len() as i32;
        item.total_episodes = counts.iter().copied().sum();
        item.season_episode_counts = counts;
        if has_any_mins {
            item.season_episode_runtimes = season_pairs
                .iter()
                .map(|&(eps, mins)| vec![mins.max(0).saturating_mul(60); eps.max(0) as usize])
                .collect();
        }
    } else if item.total_episodes > 0 {
        item.total_seasons = 1;
        item.season_episode_counts = vec![item.total_episodes];
        if item.runtime > 0 {
            item.season_episode_runtimes =
                vec![vec![item.runtime.saturating_mul(60); item.total_episodes as usize]];
        }
    }
    Some(item)
}

pub fn pick_best_suggestion_imdb_id(
    val: &Value,
    target_title: &str,
    target_year: &str,
    is_series: bool,
) -> Option<String> {
    let arr = val.get("d").and_then(Value::as_array)?;
    let target_title_norm = normalize_title_for_match(target_title);
    let target_year_clean = target_year.trim();

    #[derive(Clone)]
    struct Candidate {
        id: String,
        year_match: bool,
        title_exact: bool,
        rank: i64,
    }

    let mut candidates = Vec::new();
    for entry in arr {
        let Some(id) = entry.get("id").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        if !id.starts_with("tt") {
            continue;
        }

        let q = entry.get("q").and_then(Value::as_str).unwrap_or("");
        let qid = entry.get("qid").and_then(Value::as_str).unwrap_or("");
        let entry_is_series = matches!(
            qid.trim().to_ascii_lowercase().as_str(),
            "tvseries" | "tvminiseries" | "tv_series" | "tv_mini_series"
        ) || matches!(
            q.trim().to_ascii_lowercase().as_str(),
            "tv series" | "tv mini-series" | "tv mini series"
        );
        let entry_is_movie = matches!(
            qid.trim().to_ascii_lowercase().as_str(),
            "movie" | "tvmovie" | "tv_movie"
        ) || matches!(
            q.trim().to_ascii_lowercase().as_str(),
            "feature" | "movie" | "tv movie"
        );

        if is_series && !entry_is_series {
            continue;
        }
        if !is_series && !entry_is_movie {
            continue;
        }

        let entry_title = entry.get("l").and_then(Value::as_str).unwrap_or("");
        let title_exact = !target_title_norm.is_empty()
            && normalize_title_for_match(entry_title) == target_title_norm;

        let entry_year = entry
            .get("y")
            .and_then(|v| {
                v.as_i64()
                    .map(|n| n.to_string())
                    .or_else(|| v.as_str().map(str::to_string))
            })
            .or_else(|| {
                entry
                    .get("yr")
                    .and_then(Value::as_str)
                    .map(|s| s.chars().take(4).collect())
            })
            .unwrap_or_default();

        let year_match = !target_year_clean.is_empty() && entry_year == target_year_clean;
        let rank = entry.get("rank").and_then(Value::as_i64).unwrap_or(i64::MAX);

        candidates.push(Candidate {
            id: id.to_string(),
            year_match,
            title_exact,
            rank,
        });
    }

    candidates.sort_by_key(|c| (!c.year_match, !c.title_exact, c.rank));
    candidates.into_iter().next().map(|c| c.id)
}

fn normalize_title_for_match(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

fn matches_category(item: &MediaItem, category: MediaCategory) -> bool {
    match category {
        MediaCategory::All => true,
        MediaCategory::Movies => item.media_type == "movie" && !item.is_anime,
        MediaCategory::WebSeries => item.media_type == "tv" && !item.is_anime,
        MediaCategory::Anime => item.is_anime || item.genres.is_empty(),
    }
}

fn paginate_slice(items: Vec<MediaItem>, page: u32, page_size: usize) -> PaginatedResults {
    let total_pages = items.len().div_ceil(page_size).max(1) as u32;
    let clamped_page = page.clamp(1, total_pages);
    let start = ((clamped_page - 1) as usize) * page_size;
    let end = (start + page_size).min(items.len());
    let slice = if start < items.len() {
        items[start..end].to_vec()
    } else {
        Vec::new()
    };

    PaginatedResults {
        items: slice,
        page: clamped_page,
        total_pages,
    }
}

pub fn round_one_decimal(val: f64) -> f64 {
    if val <= 0.0 {
        0.0
    } else {
        (val * 10.0).round() / 10.0
    }
}

/// Resize IMDb CDN poster URLs (`_V1_.jpg` or sized variants) to `_V1_SX500.jpg` for crisp cards.
pub fn resize_imdb_poster_url(raw_url: &str) -> String {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some(replaced) = trimmed.strip_suffix("._V1_.jpg") {
        return format!("{replaced}._V1_SX500.jpg");
    }
    if let Some(replaced) = trimmed.strip_suffix("_V1_.jpg") {
        return format!("{replaced}_V1_SX500.jpg");
    }
    if let Some(idx) = trimmed.rfind("._V1_") {
        let lower = trimmed.to_ascii_lowercase();
        if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
            return format!("{}._V1_SX500.jpg", &trimmed[..idx]);
        }
    }
    trimmed.to_string()
}

pub fn encode_uri_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            use std::fmt::Write;
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

pub fn parse_suggestion_response(val: &Value) -> Vec<MediaItem> {
    parse_suggestion_with_rank(val)
        .into_iter()
        .map(|(item, _)| item)
        .collect()
}

pub fn parse_suggestion_with_rank(val: &Value) -> Vec<(MediaItem, i64)> {
    let Some(arr) = val.get("d").and_then(Value::as_array) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for entry in arr {
        let Some(id) = entry.get("id").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        if !id.starts_with("tt") {
            continue;
        }

        let Some(title) = entry
            .get("l")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };

        let q = entry.get("q").and_then(Value::as_str).unwrap_or("");
        let qid = entry.get("qid").and_then(Value::as_str).unwrap_or("");
        let Some(media_type) = map_imdb_type_str(q, qid) else {
            continue;
        };

        let release_year = entry
            .get("y")
            .and_then(|v| {
                v.as_i64()
                    .map(|n| n.to_string())
                    .or_else(|| v.as_str().map(str::to_string))
            })
            .or_else(|| {
                entry
                    .get("yr")
                    .and_then(Value::as_str)
                    .map(|s| s.chars().take(4).collect())
            })
            .unwrap_or_default();

        let poster_path = entry
            .get("i")
            .and_then(|i| i.get("imageUrl"))
            .and_then(Value::as_str)
            .map(resize_imdb_poster_url)
            .unwrap_or_default();

        let cast = entry
            .get("s")
            .and_then(Value::as_str)
            .map(parse_starring_csv)
            .unwrap_or_default();

        let rank = entry.get("rank").and_then(Value::as_i64).unwrap_or(999_999);

        out.push((
            MediaItem {
                imdb_id: id.to_string(),
                tmdb_id: 0,
                media_type: media_type.to_string(),
                is_anime: false,
                title: title.to_string(),
                original_title: String::new(),
                tagline: String::new(),
                overview: String::new(),
                release_year,
                poster_path,
                backdrop_path: String::new(),
                imdb_rating: 0.0,
                tmdb_rating: 0.0,
                data_source: "IMDb".to_string(),
                genres: Vec::new(),
                runtime: 0,
                total_seasons: 0,
                total_episodes: 0,
                season_episode_counts: Vec::new(),
                season_episode_runtimes: Vec::new(),
                cast,
                trailer_url: None,
                watch_providers: None,
                rotten_tomatoes: None,
                metacritic_score: None,
            },
            rank,
        ));
    }

    out
}

fn map_imdb_type_str(q: &str, qid: &str) -> Option<&'static str> {
    let q_lower = q.trim().to_ascii_lowercase();
    let qid_lower = qid.trim().to_ascii_lowercase();

    match qid_lower.as_str() {
        "tvseries" | "tvminiseries" | "tv_series" | "tv_mini_series" => return Some("tv"),
        "movie" | "tvmovie" | "tv_movie" | "short" | "video" | "tvspecial" => return Some("movie"),
        _ => {}
    }

    match q_lower.as_str() {
        "tv series" | "tv mini-series" | "tv mini series" | "tvseries" => Some("tv"),
        "feature" | "movie" | "tv movie" | "short" | "video" | "tv special" | "" => Some("movie"),
        _ if q_lower.contains("series") => Some("tv"),
        _ => Some("movie"),
    }
}

fn parse_starring_csv(s: &str) -> Vec<CastMember> {
    s.split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .take(12)
        .map(|name| CastMember {
            id: 0,
            name: name.to_string(),
            character: String::new(),
            profile_path: String::new(),
        })
        .collect()
}

fn parse_omdb_search_response(val: &Value, page: u32) -> Result<PaginatedResults, String> {
    let ok = val
        .get("Response")
        .and_then(Value::as_str)
        .map(|s| s.eq_ignore_ascii_case("True"))
        .unwrap_or(false);
    if !ok {
        return Ok(PaginatedResults {
            items: Vec::new(),
            page: page.max(1),
            total_pages: 1,
        });
    }

    let total_results = val
        .get("totalResults")
        .and_then(Value::as_str)
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    let total_pages = total_results.div_ceil(10).max(1) as u32;

    let arr = val
        .get("Search")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let mut items = Vec::new();
    for entry in arr {
        let Some(imdb_id) = entry.get("imdbID").and_then(Value::as_str) else {
            continue;
        };
        if !imdb_id.starts_with("tt") {
            continue;
        }
        let Some(title) = entry.get("Title").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        if title.is_empty() {
            continue;
        }
        let omdb_type = entry.get("Type").and_then(Value::as_str).unwrap_or("movie");
        let media_type = if omdb_type.eq_ignore_ascii_case("series") {
            "tv"
        } else {
            "movie"
        };
        let release_year = entry
            .get("Year")
            .and_then(Value::as_str)
            .map(|s| s.chars().take(4).collect::<String>())
            .unwrap_or_default();
        let poster_path = entry
            .get("Poster")
            .and_then(Value::as_str)
            .filter(|p| !p.eq_ignore_ascii_case("N/A"))
            .map(resize_imdb_poster_url)
            .unwrap_or_default();

        items.push(MediaItem {
            imdb_id: imdb_id.to_string(),
            tmdb_id: 0,
            media_type: media_type.to_string(),
            is_anime: false,
            title: title.to_string(),
            original_title: String::new(),
            tagline: String::new(),
            overview: String::new(),
            release_year,
            poster_path,
            backdrop_path: String::new(),
            imdb_rating: 0.0,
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
        });
    }

    Ok(PaginatedResults {
        items,
        page: page.max(1),
        total_pages,
    })
}

pub fn parse_omdb_detail_response(val: &Value) -> Option<MediaItem> {
    let ok = val
        .get("Response")
        .and_then(Value::as_str)
        .map(|s| s.eq_ignore_ascii_case("True"))
        .unwrap_or(false);
    if !ok {
        return None;
    }

    let imdb_id = val.get("imdbID").and_then(Value::as_str)?.trim().to_string();
    let title = omdb_str(val, "Title");
    if title.is_empty() {
        return None;
    }

    let media_type = if omdb_str(val, "Type").eq_ignore_ascii_case("series") {
        "tv"
    } else {
        "movie"
    };
    let release_year = omdb_str(val, "Year").chars().take(4).collect();
    let imdb_rating = round_one_decimal(omdb_str(val, "imdbRating").parse::<f64>().unwrap_or(0.0));
    let overview = omdb_str(val, "Plot");
    let genres: Vec<String> = omdb_str(val, "Genre")
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    let runtime = parse_omdb_runtime_minutes(&omdb_str(val, "Runtime"));
    let total_seasons = omdb_str(val, "totalSeasons").parse::<i32>().unwrap_or(0);
    let poster_path = resize_imdb_poster_url(&omdb_str(val, "Poster"));
    let cast = parse_starring_csv(&omdb_str(val, "Actors"));

    let mut rotten_tomatoes: Option<String> = None;
    let mut metacritic_score: Option<String> = None;

    if let Some(ratings) = val.get("Ratings").and_then(Value::as_array) {
        for r in ratings {
            let source = r.get("Source").and_then(Value::as_str).unwrap_or("").trim();
            let value = r.get("Value").and_then(Value::as_str).unwrap_or("").trim();
            if source.eq_ignore_ascii_case("Rotten Tomatoes") && !value.is_empty() {
                rotten_tomatoes = Some(value.to_string());
            } else if source.eq_ignore_ascii_case("Metacritic") && !value.is_empty() {
                metacritic_score = Some(value.to_string());
            }
        }
    }
    if metacritic_score.is_none() {
        let meta = omdb_str(val, "Metascore");
        if !meta.is_empty() {
            metacritic_score = Some(format!("{meta}/100"));
        }
    }

    let country = omdb_str(val, "Country").to_ascii_lowercase();
    let language = omdb_str(val, "Language").to_ascii_lowercase();
    let has_animation = genres.iter().any(|g| g.eq_ignore_ascii_case("Animation"));
    let is_anime = has_animation && (country.contains("japan") || language.contains("japanese"));

    Some(MediaItem {
        imdb_id,
        tmdb_id: 0,
        media_type: media_type.to_string(),
        is_anime,
        title,
        original_title: String::new(),
        tagline: String::new(),
        overview,
        release_year,
        poster_path,
        backdrop_path: String::new(),
        imdb_rating,
        tmdb_rating: 0.0,
        data_source: "IMDb".to_string(),
        genres,
        runtime,
        total_seasons,
        total_episodes: 0,
        season_episode_counts: Vec::new(),
        season_episode_runtimes: Vec::new(),
        cast,
        trailer_url: None,
        watch_providers: None,
        rotten_tomatoes,
        metacritic_score,
    })
}

fn omdb_str(val: &Value, key: &str) -> String {
    val.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("N/A"))
        .unwrap_or("")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn suggestion_url_uses_first_char_lowercase() {
        assert_eq!(
            ImdbClient::suggestion_url("Breaking Bad"),
            "https://v3.sg.media-imdb.com/suggestion/b/Breaking%20Bad.json"
        );
        assert_eq!(
            ImdbClient::suggestion_url("  1917 "),
            "https://v3.sg.media-imdb.com/suggestion/1/1917.json"
        );
        assert_eq!(
            ImdbClient::suggestion_url("???"),
            "https://v3.sg.media-imdb.com/suggestion/x/%3F%3F%3F.json"
        );
    }

    #[test]
    fn suggestion_json_filters_people_maps_types_and_resizes_posters() {
        let payload = json!({
            "d": [
                {
                    "id": "nm0000151",
                    "l": "Morgan Freeman",
                    "s": "Actor, The Shawshank Redemption"
                },
                {
                    "id": "tt0111161",
                    "l": "The Shawshank Redemption",
                    "q": "feature",
                    "qid": "movie",
                    "y": 1994,
                    "s": "Tim Robbins, Morgan Freeman",
                    "i": {
                        "imageUrl": "https://m.media-amazon.com/images/M/MV5BNDE3ODcxYzMt._V1_.jpg"
                    }
                },
                {
                    "id": "tt0903747",
                    "l": "Breaking Bad",
                    "q": "TV series",
                    "qid": "tvSeries",
                    "yr": "2008-2013",
                    "s": "Bryan Cranston, Aaron Paul",
                    "i": {
                        "imageUrl": "https://m.media-amazon.com/images/M/BB._V1_UX128_CR0,3,128,176_AL_.jpg"
                    }
                },
                {
                    "id": "tt7366338",
                    "l": "Chernobyl",
                    "q": "TV mini-series",
                    "qid": "tvMiniSeries",
                    "y": 2019,
                    "s": "Jessie Buckley, Jared Harris"
                }
            ]
        });

        let items = parse_suggestion_response(&payload);
        assert_eq!(items.len(), 3);

        assert_eq!(items[0].imdb_id, "tt0111161");
        assert_eq!(items[0].media_type, "movie");
        assert_eq!(items[0].release_year, "1994");
        assert_eq!(items[0].data_source, "IMDb");
        assert_eq!(
            items[0].poster_path,
            "https://m.media-amazon.com/images/M/MV5BNDE3ODcxYzMt._V1_SX500.jpg"
        );
        assert_eq!(items[0].cast.len(), 2);
        assert_eq!(items[0].cast[0].name, "Tim Robbins");

        assert_eq!(items[1].imdb_id, "tt0903747");
        assert_eq!(items[1].media_type, "tv");
        assert_eq!(items[1].release_year, "2008");
        assert_eq!(
            items[1].poster_path,
            "https://m.media-amazon.com/images/M/BB._V1_SX500.jpg"
        );

        assert_eq!(items[2].imdb_id, "tt7366338");
        assert_eq!(items[2].media_type, "tv");
    }

    #[test]
    fn disambiguates_the_odyssey_2026_by_year_type_and_lowest_rank() {
        let odyssey_payload = json!({
            "d": [
                {
                    "id": "tt0118414",
                    "l": "The Odyssey",
                    "q": "TV mini-series",
                    "qid": "tvMiniSeries",
                    "rank": 2724,
                    "y": 1997
                },
                {
                    "id": "tt40188305",
                    "l": "The Odyssey",
                    "q": "feature",
                    "qid": "movie",
                    "rank": 25064,
                    "y": 2026
                },
                {
                    "id": "tt33764258",
                    "l": "The Odyssey",
                    "q": "feature",
                    "qid": "movie",
                    "rank": 9,
                    "y": 2026
                },
                {
                    "id": "tt41605854",
                    "l": "The Odyssey",
                    "q": "feature",
                    "qid": "movie",
                    "rank": 2943,
                    "y": 2026
                }
            ]
        });

        assert_eq!(
            pick_best_suggestion_imdb_id(&odyssey_payload, "The Odyssey", "2026", false),
            Some("tt33764258".to_string())
        );
        assert_eq!(
            pick_best_suggestion_imdb_id(&odyssey_payload, "The Odyssey", "1997", true),
            Some("tt0118414".to_string())
        );
    }

    #[test]
    fn omdb_detail_parses_rotten_tomatoes_metacritic_and_imdb_rating() {
        let payload = json!({
            "Response": "True",
            "imdbID": "tt1375666",
            "Title": "Inception",
            "Year": "2010",
            "Type": "movie",
            "Runtime": "148 min",
            "Genre": "Action, Adventure, Sci-Fi",
            "Actors": "Leonardo DiCaprio, Joseph Gordon-Levitt, Elliot Page",
            "Plot": "A thief who steals corporate secrets through the use of dream-sharing technology.",
            "Poster": "https://m.media-amazon.com/images/M/INCEPTION._V1_.jpg",
            "Metascore": "74",
            "imdbRating": "8.8",
            "Country": "United States, United Kingdom",
            "Language": "English, Japanese, French",
            "Ratings": [
                { "Source": "Internet Movie Database", "Value": "8.8/10" },
                { "Source": "Rotten Tomatoes", "Value": "87%" },
                { "Source": "Metacritic", "Value": "74/100" }
            ]
        });

        let item = parse_omdb_detail_response(&payload).unwrap();
        assert_eq!(item.imdb_id, "tt1375666");
        assert_eq!(item.imdb_rating, 8.8);
        assert_eq!(item.rotten_tomatoes.as_deref(), Some("87%"));
        assert_eq!(item.metacritic_score.as_deref(), Some("74/100"));
        assert_eq!(item.runtime, 148);
        assert_eq!(item.genres, vec!["Action", "Adventure", "Sci-Fi"]);
        assert_eq!(item.cast.len(), 3);
        assert_eq!(item.cast[0].name, "Leonardo DiCaprio");
    }

    #[test]
    fn parse_imdb_json_ld_html_extracts_overview_genres_iso_runtime_and_cast() {
        assert_eq!(parse_iso8601_duration_minutes("PT2H35M"), 155);
        assert_eq!(parse_iso8601_duration_minutes("PT45M"), 45);
        assert_eq!(parse_iso8601_duration_minutes("PT2H"), 120);
        assert_eq!(parse_iso8601_duration_minutes(""), 0);

        let html = r#"
            <!DOCTYPE html>
            <html>
            <head>
                <script type="application/ld+json">{
                    "@context": "https://schema.org",
                    "@type": "Movie",
                    "name": "The Odyssey",
                    "image": "https://m.media-amazon.com/images/M/ODY._V1_.jpg",
                    "description": "Odysseus&apos; perilous journey home &amp; triumph&#39;s price.",
                    "genre": ["Action", "Adventure", "Drama"],
                    "datePublished": "2026-07-17",
                    "duration": "PT2H35M",
                    "aggregateRating": {
                        "@type": "AggregateRating",
                        "ratingValue": 8.4
                    },
                    "actor": [
                        {"@type": "Person", "name": "Matt Damon"},
                        {"@type": "Person", "name": "Tom Holland"}
                    ]
                }</script>
            </head>
            <body></body>
            </html>
        "#;

        let parsed = parse_imdb_json_ld_html(html, "tt33764258").expect("should parse JSON-LD");
        assert_eq!(parsed.imdb_id, "tt33764258");
        assert_eq!(parsed.media_type, "movie");
        assert_eq!(
            parsed.overview,
            "Odysseus' perilous journey home & triumph's price."
        );
        assert_eq!(parsed.genres, vec!["Action", "Adventure", "Drama"]);
        assert_eq!(parsed.runtime, 155);
        assert_eq!(parsed.imdb_rating, 8.4);
        assert_eq!(parsed.release_year, "2026");
        assert_eq!(
            parsed.poster_path,
            "https://m.media-amazon.com/images/M/ODY._V1_SX500.jpg"
        );
        assert_eq!(parsed.cast.len(), 2);
        assert_eq!(parsed.cast[0].name, "Matt Damon");
        assert_eq!(parsed.cast[1].name, "Tom Holland");
    }

    #[test]
    fn tvmaze_summary_strips_html_tags_and_maps_cast() {
        let payload = serde_json::json!({
            "id": 169,
            "name": "Breaking Bad",
            "premiered": "2008-01-20",
            "averageRuntime": 49,
            "genres": ["Drama", "Crime", "Thriller"],
            "summary": "<p><b>Breaking Bad</b> follows Walter White&#39;s descent &amp; metamorphosis.<br/>New dangers await.</p>",
            "externals": { "imdb": "tt0903747" },
            "image": { "original": "https://static.tvmaze.com/uploads/images/original_untouched/0/2400.jpg" },
            "_embedded": {
                "cast": [
                    {
                        "person": {
                            "id": 14567,
                            "name": "Bryan Cranston",
                            "image": { "medium": "https://static.tvmaze.com/cast/bryan.jpg" }
                        },
                        "character": { "name": "Walter White" }
                    }
                ]
            }
        });

        let parsed = parse_tvmaze_show_json(&payload).expect("should parse TVMaze show JSON");
        assert_eq!(
            parsed.overview,
            "Breaking Bad follows Walter White's descent & metamorphosis. New dangers await."
        );
        assert_eq!(parsed.genres, vec!["Drama", "Crime", "Thriller"]);
        assert_eq!(parsed.runtime, 49);
        assert_eq!(parsed.release_year, "2008");
        assert_eq!(parsed.cast.len(), 1);
        assert_eq!(parsed.cast[0].name, "Bryan Cranston");
        assert_eq!(parsed.cast[0].character, "Walter White");
        assert_eq!(
            parsed.cast[0].profile_path,
            "https://static.tvmaze.com/cast/bryan.jpg"
        );
        assert!(!parsed.is_anime);
    }

    #[test]
    fn parse_tvmaze_show_json_distinguishes_japanese_anime_from_western_animation() {
        let jp_network_anime = serde_json::json!({
            "id": 70001,
            "name": "My Instant Death Ability Is Overpowered",
            "type": "Animation",
            "language": "Japanese",
            "premiered": "2024-01-05",
            "averageRuntime": 24,
            "genres": ["Anime", "Action", "Fantasy"],
            "network": { "name": "Tokyo MX", "country": { "code": "JP" } },
            "summary": "<p>An ordinary high school student awakens an instant death ability.</p>",
            "externals": { "imdb": "tt29927100" }
        });
        let parsed_jp =
            parse_tvmaze_show_json(&jp_network_anime).expect("should parse Japanese anime");
        assert!(parsed_jp.is_anime);

        let jp_lang_only_anime = serde_json::json!({
            "id": 70002,
            "name": "Test JP WebChannel Anime",
            "type": "Animation",
            "language": "Japanese",
            "genres": ["Adventure"],
            "webChannel": { "name": "ABEMA", "country": { "code": "JP" } }
        });
        let parsed_jp_web =
            parse_tvmaze_show_json(&jp_lang_only_anime).expect("should parse JP webChannel anime");
        assert!(parsed_jp_web.is_anime);

        let jp_language_no_country = serde_json::json!({
            "id": 70003,
            "name": "Language Only Anime",
            "type": "Animation",
            "language": "Japanese",
            "genres": []
        });
        let parsed_lang =
            parse_tvmaze_show_json(&jp_language_no_country).expect("should parse JP language anime");
        assert!(parsed_lang.is_anime);

        let western_arcane = serde_json::json!({
            "id": 43865,
            "name": "Arcane",
            "type": "Animation",
            "language": "English",
            "premiered": "2021-11-06",
            "averageRuntime": 42,
            "genres": ["Drama", "Action", "Science-Fiction"],
            "network": null,
            "webChannel": { "name": "Netflix", "country": { "code": "US" } },
            "summary": "<p>Set in utopian Piltover and the oppressed underground of Zaun.</p>",
            "externals": { "imdb": "tt11126994" }
        });
        let parsed_arcane =
            parse_tvmaze_show_json(&western_arcane).expect("should parse Arcane");
        assert!(!parsed_arcane.is_anime);
    }

    #[test]
    fn parse_jikan_exact_anime_match_requires_exact_title_and_matching_year() {
        let payload = serde_json::json!({
            "data": [
                {
                    "title": "Sokushi Cheat ga Saikyou sugite, Isekai no Yatsura ga Marude Aite ni Naranai n desu ga.",
                    "title_english": "My Instant Death Ability Is Overpowered",
                    "year": 2024
                }
            ]
        });
        assert!(parse_jikan_exact_anime_match(
            &payload,
            "My Instant Death Ability Is Overpowered",
            "2024"
        ));
        assert!(parse_jikan_exact_anime_match(
            &payload,
            "My Instant Death Ability Is Overpowered",
            ""
        ));
        assert!(!parse_jikan_exact_anime_match(
            &payload,
            "My Instant Death Ability Is Overpowered",
            "2019"
        ));
        assert!(!parse_jikan_exact_anime_match(
            &payload,
            "Instant Death",
            "2024"
        ));
    }

    #[test]
    fn jikan_anime_cleans_mal_rewrite_and_extracts_episodes_and_duration() {
        assert_eq!(parse_jikan_duration_minutes("24 min per ep"), 24);
        assert_eq!(parse_jikan_duration_minutes("1 hr 52 min"), 112);

        let payload = serde_json::json!({
            "data": [
                {
                    "mal_id": 52991,
                    "title": "Sousou no Frieren",
                    "title_english": "Frieren: Beyond Journey's End",
                    "synopsis": "After a ten-year quest to defeat the Demon King, elven mage Frieren begins a new journey.\n\n[Written by MAL Rewrite]",
                    "episodes": 28,
                    "duration": "24 min per ep",
                    "year": 2023,
                    "genres": [{ "name": "Adventure" }, { "name": "Drama" }, { "name": "Fantasy" }]
                }
            ]
        });

        let parsed = parse_jikan_anime_search_response(&payload, "Frieren", "2023")
            .expect("should parse Jikan anime JSON");
        assert!(parsed.is_anime);
        assert_eq!(
            parsed.overview,
            "After a ten-year quest to defeat the Demon King, elven mage Frieren begins a new journey."
        );
        assert_eq!(parsed.genres, vec!["Adventure", "Drama", "Fantasy"]);
        assert_eq!(parsed.total_episodes, 28);
        assert_eq!(parsed.runtime, 24);
    }

    #[test]
    fn wikidata_and_wikipedia_extract_parsers_work_cleanly() {
        let wd_search = serde_json::json!({
            "query": {
                "search": [{ "title": "Q163872" }]
            }
        });
        let qid = parse_wikidata_qid(&wd_search).expect("should extract QID");
        assert_eq!(qid, "Q163872");

        let wd_entity = serde_json::json!({
            "entities": {
                "Q163872": {
                    "sitelinks": { "enwiki": { "title": "Interstellar (film)" } },
                    "descriptions": { "en": { "value": "2014 science fiction film by Christopher Nolan" } }
                }
            }
        });
        let (sitelink, desc) = parse_wikidata_entity_sitelink_and_desc(&wd_entity, "Q163872");
        assert_eq!(sitelink.as_deref(), Some("Interstellar (film)"));
        assert_eq!(
            desc.as_deref(),
            Some("2014 science fiction film by Christopher Nolan")
        );

        let wiki_search = serde_json::json!({
            "query": {
                "search": [
                    { "title": "Interstellar (disambiguation)" },
                    { "title": "Interstellar (film)" }
                ]
            }
        });
        assert_eq!(
            parse_wikipedia_search_title(&wiki_search, "Interstellar").as_deref(),
            Some("Interstellar (film)")
        );

        let wiki_extract = serde_json::json!({
            "query": {
                "pages": {
                    "42080168": {
                        "pageid": 42080168,
                        "title": "Interstellar (film)",
                        "extract": "  Interstellar is a 2014 epic science fiction film co-written, directed, and produced by Christopher Nolan.  "
                    }
                }
            }
        });
        assert_eq!(
            parse_wikipedia_extract_response(&wiki_extract).as_deref(),
            Some("Interstellar is a 2014 epic science fiction film co-written, directed, and produced by Christopher Nolan.")
        );

        let anilist_ok = serde_json::json!({
            "data": {
                "Media": {
                    "bannerImage": "https://s4.anilist.co/file/anilistcdn/media/anime/banner/21-wf37VakJmZqs.jpg"
                }
            }
        });
        assert_eq!(
            parse_anilist_banner_response(&anilist_ok).as_deref(),
            Some("https://s4.anilist.co/file/anilistcdn/media/anime/banner/21-wf37VakJmZqs.jpg")
        );
        let anilist_null = serde_json::json!({ "data": { "Media": { "bannerImage": null } } });
        assert!(parse_anilist_banner_response(&anilist_null).is_none());

        let tvmaze_seasons = serde_json::json!([
            { "id": 1, "number": 1, "episodeOrder": 10 },
            { "id": 2, "number": 2, "episodeOrder": null },
            { "id": 3, "number": 3, "episodeOrder": 8 }
        ]);
        let tvmaze_episodes = serde_json::json!([
            { "id": 101, "season": 2, "number": 1 },
            { "id": 102, "season": 2, "number": 2 },
            { "id": 103, "season": 2, "number": 3 }
        ]);
        assert_eq!(
            parse_tvmaze_seasons_json(&tvmaze_seasons, Some(&tvmaze_episodes)),
            vec![10, 3, 8]
        );

        let jikan_rel = serde_json::json!({
            "data": [
                { "relation": "Side story", "entry": [{ "mal_id": 999, "type": "anime" }] },
                { "relation": "Prequel", "entry": [{ "mal_id": 100, "type": "anime" }] },
                { "relation": "Sequel", "entry": [{ "mal_id": 200, "type": "anime" }] }
            ]
        });
        assert_eq!(
            parse_jikan_relations_sequel_prequel(&jikan_rel),
            (Some(100), Some(200))
        );
    }

    #[test]
    fn parse_imdb_graphql_and_tvmaze_episode_runtimes_across_multiple_seasons() {
        let s1_payload = json!({
            "data": {
                "title": {
                    "episodes": {
                        "episodes": {
                            "edges": [
                                {
                                    "node": {
                                        "series": { "episodeNumber": { "seasonNumber": 1, "episodeNumber": 1 } },
                                        "runtime": { "seconds": 2820 }
                                    }
                                },
                                {
                                    "node": {
                                        "series": { "episodeNumber": { "seasonNumber": 1, "episodeNumber": 2 } },
                                        "runtime": { "seconds": 3480 }
                                    }
                                }
                            ]
                        }
                    }
                }
            }
        });
        let s2_payload = json!({
            "data": {
                "title": {
                    "episodes": {
                        "episodes": {
                            "edges": [
                                {
                                    "node": {
                                        "series": { "episodeNumber": { "seasonNumber": 2, "episodeNumber": 1 } },
                                        "runtime": { "seconds": 4680 }
                                    }
                                }
                            ]
                        }
                    }
                }
            }
        });

        let mut records = parse_imdb_episode_runtimes_page(&s1_payload);
        records.extend(parse_imdb_episode_runtimes_page(&s2_payload));
        let (counts, runtimes) = assemble_season_episode_data(&records);
        assert_eq!(counts, vec![2, 1]);
        assert_eq!(runtimes, vec![vec![2820, 3480], vec![4680]]);

        let tvmaze_eps = json!([
            { "id": 1, "season": 1, "number": 1, "runtime": 43 },
            { "id": 2, "season": 1, "number": 2, "runtime": 52 },
            { "id": 3, "season": 2, "number": 1, "runtime": 65 }
        ]);
        let (tv_counts, tv_runtimes) = parse_tvmaze_episodes_runtimes_json(&tvmaze_eps);
        assert_eq!(tv_counts, vec![2, 1]);
        assert_eq!(tv_runtimes, vec![vec![2580, 3120], vec![3900]]);

        let omdb_season = json!({
            "Response": "True",
            "Episodes": [
                { "Episode": "1", "Runtime": "47 min" },
                { "Episode": "2", "Runtime": "78 min" }
            ]
        });
        assert_eq!(
            parse_omdb_season_episodes(&omdb_season),
            vec![(1, 2820), (2, 4680)]
        );
    }

    #[test]
    fn wikidata_p2047_and_imdb_next_data_episode_runtime_parsers_work() {
        let wd_claims = json!({
            "entities": {
                "Q204228": {
                    "claims": {
                        "P2047": [{
                            "mainsnak": {
                                "datavalue": {
                                    "value": {
                                        "amount": "+43",
                                        "unit": "http://www.wikidata.org/entity/Q7727"
                                    }
                                }
                            }
                        }]
                    }
                }
            }
        });
        assert_eq!(
            parse_wikidata_episode_runtime_minutes(&wd_claims, "Q204228"),
            Some(43)
        );

        let wd_tmdb_claims = json!({
            "entities": {
                "Q190050": {
                    "claims": {
                        "P4947": [{
                            "mainsnak": {
                                "datavalue": { "value": "550" }
                            }
                        }],
                        "P4983": [{
                            "mainsnak": {
                                "datavalue": { "value": "259909" }
                            }
                        }]
                    }
                }
            }
        });
        assert_eq!(
            parse_wikidata_tmdb_id(&wd_tmdb_claims, "Q190050", false),
            Some(550)
        );
        assert_eq!(
            parse_wikidata_tmdb_id(&wd_tmdb_claims, "Q190050", true),
            Some(259909)
        );

        let next_html = r#"<html><head><script id="__NEXT_DATA__" type="application/json">{"props":{"pageProps":{"contentData":{"entityMetadata":{"runtime":{"seconds":2580}},"section":{"episodes":{"items":[{"season":"3","episode":"16","runtime":{"seconds":2580}},{"season":"3","episode":"17","runtime":"44m"}]}}}}}}</script></head></html>"#;
        let parsed = parse_imdb_episodes_next_data_html(next_html, 3);
        assert_eq!(parsed, vec![(3, 16, 2580), (3, 17, 2640)]);
    }

    #[test]
    #[ignore = "requires live network access to IMDb/Wikidata"]
    fn live_mentalist_s3e16_runtime() {
        install_rustls_provider();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let s3e16_secs = rt.block_on(async {
            let client = resilient_client_builder().build().unwrap();
            let mut secs = fetch_imdb_episode_runtimes(&client, "tt1196946", 7)
                .await
                .and_then(|(_, runtimes)| runtimes.get(2).and_then(|s| s.get(15)).copied())
                .unwrap_or(0);
            if secs <= 0 || secs == 3600 {
                if let Some(mins) = fetch_wikidata_episode_runtime_minutes(&client, "tt1196946").await {
                    secs = mins * 60;
                }
            }
            secs
        });
        println!("The Mentalist S3E16 resolved runtime: {}s ({}m)", s3e16_secs, s3e16_secs / 60);
        assert!(
            (2400..=2760).contains(&s3e16_secs),
            "expected ~43 min (2400..=2760s), got {s3e16_secs}s"
        );
    }

    #[test]
    fn scifi_seed_sets_preserve_existing_and_include_expanded_titles() {
        let movies = genre_movie_titles(MediaGenre::SciFi);
        for title in [
            "dune",
            "interstellar",
            "project hail mary",
            "edge of tomorrow",
            "annihilation",
            "minority report",
            "the thing",
        ] {
            assert!(movies.contains(&title), "missing Sci-Fi movie seed '{title}'");
        }

        let series = genre_series_titles(MediaGenre::SciFi);
        for title in [
            "severance",
            "dark",
            "for all mankind",
            "devs",
            "scavengers reign",
            "altered carbon",
            "from",
        ] {
            assert!(series.contains(&title), "missing Sci-Fi series seed '{title}'");
        }

        let anime = genre_anime_titles(MediaGenre::SciFi);
        for title in [
            "steins gate",
            "cowboy bebop",
            "pluto",
            "parasyte",
            "summer time rendering",
            "planetes",
            "heavenly delusion",
        ] {
            assert!(anime.contains(&title), "missing Sci-Fi anime seed '{title}'");
        }
    }

    #[test]
    fn infer_genres_from_seed_titles_resolves_dune_part_two_without_api() {
        let inferred = infer_genres_from_seed_titles("Dune: Part Two", MediaCategory::Movies);
        assert!(
            !inferred.is_empty(),
            "expected non-empty inferred genres for Dune: Part Two"
        );
        assert!(
            inferred.contains(&MediaGenre::SciFi),
            "expected SciFi in inferred genres: {inferred:?}"
        );
        assert_eq!(inferred[0], MediaGenre::SciFi);

        let mentalist_none = infer_genres_from_seed_titles("Transformers", MediaCategory::Movies);
        assert!(
            !mentalist_none.contains(&MediaGenre::Horror),
            "word-boundary match must not falsely trigger on partial substrings"
        );
    }
}
