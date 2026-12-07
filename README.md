# CineVault

A fast, local-first native desktop media gallery and personal watchlist application for **Movies**, **Web Series**, and **Anime**, built in Rust with `eframe`/`egui` and embedded SQLite.

## Key Features

- **Unified Discovery & Smart Anime Detection**: Browse Movies, Web Series, and Anime across unified categories (`All`, `Movies`, `Web Series`, `Anime`) with automatic anime classification. Works out of the box using IMDb suggestion feeds and syncable IMDb ratings data, with optional OMDb and TMDB enrichment.
- **Global Search with Live Autocomplete (`Ctrl+K`)**: Press `Ctrl+K` anywhere to jump to the search bar with debounced live autocomplete suggestions and keyboard navigation (`↑` / `↓` / `Enter` / `Esc`).
- **Offline SQLite Personal Library**: All watchlist data is stored locally in `cinevault.db` across **6 watch statuses**:
  - `Watching`
  - `Completed`
  - `Plan to Watch`
  - `Watch Later`
  - `On Hold`
  - `Dropped`
  Includes status filters, search, personal ratings, notes, and sorting (`Recently Added`, `IMDb Rating`, `Personal Rating`, `Title (A-Z)`).
- **`+1 Ep` Progress Tracking**: Increment watched episodes directly from library/poster cards or inside the details view for series and anime.
- **Widescreen Details View**: Full media overview featuring widescreen backdrops, cast list, ratings (IMDb, TMDB, Rotten Tomatoes, Metacritic via OMDb), **Watch Trailer** links, and regional **Where to Watch** streaming providers.
- **JSON Export & Import Backups**: Export your entire personal library to JSON and re-import it anytime with duplicate-safe upsert logic.
- **SHA-256 Disk Image Caching**: Posters, backdrops, and cast images are cached on disk under `cache/images/` using SHA-256 keys for instant offline loading.

## Tech Stack

- **Language**: Rust (Edition 2024)
- **GUI Framework**: [`eframe`](https://crates.io/crates/eframe) & [`egui`](https://crates.io/crates/egui) `0.38`
- **Database**: [`rusqlite`](https://crates.io/crates/rusqlite) `0.43` (bundled SQLite)
- **Async & Networking**: [`tokio`](https://crates.io/crates/tokio) + [`reqwest`](https://crates.io/crates/reqwest) (`rustls`)
- **Data & Utilities**: `serde`, `serde_json`, `dotenvy`, `sha2`, `image`, `flate2`, `chrono`, `open`, `rfd`

## Setup & Run Instructions

### Prerequisites

- [Rust toolchain](https://rustup.rs/) (`cargo` and `rustc` supporting Rust 2024 edition, i.e., Rust 1.85+)

### 1. Configure Environment Variables

Copy the example environment file to `.env` in the project root (or alongside the compiled binary):

```bash
cp .env.example .env
```

Edit `.env` or configure keys directly inside the app's **Settings** modal:

```env
TMDB_API_KEY=your_tmdb_api_key_here
OMDB_API_KEY=your_omdb_api_key_here
TMDB_REGION=US
```

- **`OMDB_API_KEY`** *(Optional)*: Enables Rotten Tomatoes & Metacritic scores and extra metadata enrichment.
- **`TMDB_API_KEY`** *(Optional)*: Accepts a TMDB v3 API key or v4 JWT bearer token for widescreen backdrops, official trailers, regional streaming providers, cast photos, and search/discover fallback.
- **`TMDB_REGION`** *(Default: `US`)*: Two-letter country code used for regional streaming availability (e.g., `US`, `IN`, `GB`, `CA`, `AU`, `JP`).

> **Note**: Never commit `.env` or `cinevault.db` to version control. Both are excluded by `.gitignore`.

### 2. Build & Run

Run in release mode for optimal performance:

```bash
cargo run --release
```

Or build a standalone binary:

```bash
cargo build --release
```

The compiled executable will be generated at `target/release/cinevault` (or `target\release\cinevault.exe` on Windows).
