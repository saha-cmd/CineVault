use crate::config::AppConfig;
use crate::db::{Database, LibraryStatusIndex};
use crate::google_drive;
use crate::image_cache::ImageCache;
use crate::imdb::infer_genres_from_seed_titles;
use crate::media_service::{
    has_distinct_backdrop, hero_backdrop_identity_key, hydrate_items_from_ratings_db, MediaService,
};
use crate::models::{
    format_group_recommendation_heading, format_recommendation_heading, format_timestamp, AppEvent,
    LibraryEntry, LibrarySort, MediaCategory, MediaGenre, MediaItem, RecommendationShelf,
    WatchStatus,
};
use crate::ui::boot_splash::{self, eval_boot_frame, BootConfig};
use crate::ui::details_modal::{
    render_details_view, DetailsViewAction, DetailsViewState,
};
use crate::ui::discover::{render_discover_view, DiscoverUiAction, DiscoverViewState};
use crate::ui::library::{render_library_view, LibraryUiAction, LibraryViewState};
use crate::ui::settings_modal::{
    render_settings_modal, SettingsModalAction, SettingsModalState,
};
use crate::ui::theme;
use crate::ui::update_modal::{render_update_modal, UpdateModalAction, UpdateModalState};
use crate::updater::{
    self, DownloadOutcome, PendingWhatsNew, ReleaseInfo, UpdateStatus, UpdaterPersistedState,
};
use egui::{
    vec2, Align, Color32, CornerRadius, CursorIcon, Key, Layout, Margin, Modifiers, Order, Pos2,
    Rect, RichText, Sense, Stroke,
};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    Discover,
    Library,
}

struct StatusToast {
    message: String,
    is_error: bool,
    created_at: Instant,
    expires_at: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToastTone {
    Success,
    Error,
    Info,
}

fn classify_toast_tone(message: &str, is_error: bool) -> ToastTone {
    if is_error {
        return ToastTone::Error;
    }
    let lower = message.to_ascii_lowercase();
    if lower.contains("removed")
        || lower.contains("disconnected")
        || lower.contains("cleared")
        || lower.contains("skipped")
    {
        ToastTone::Info
    } else if lower.contains("saved")
        || lower.contains("updated")
        || lower.contains("added")
        || lower.contains("synced")
        || lower.contains("exported")
        || lower.contains("imported")
        || lower.contains("connected")
        || lower.contains("marked")
        || lower.contains("up to date")
    {
        ToastTone::Success
    } else {
        ToastTone::Info
    }
}

#[derive(Clone, Copy, Debug)]
struct NavCapsuleAnimState {
    target_idx: usize,
    from_rect: egui::Rect,
    current_rect: egui::Rect,
    started_at: Option<std::time::Instant>,
}

enum OutgoingPageSnapshot {
    Discover {
        category: MediaCategory,
        selected_genre: MediaGenre,
        active_query: String,
        items: Vec<MediaItem>,
        watching_entries: Vec<LibraryEntry>,
        recommendation_shelves: Vec<RecommendationShelf>,
        hero_index: usize,
    },
    Library {
        entries: Vec<LibraryEntry>,
        total_count: usize,
        status_counts: HashMap<WatchStatus, usize>,
        status_filter: Option<WatchStatus>,
        search_query: String,
        sort: LibrarySort,
    },
}

struct PageSlideTransition {
    from_idx: usize,
    to_idx: usize,
    direction: f32, // +1.0 when capsule moves right (to_idx > from_idx), -1.0 when left
    started_at: Instant,
    outgoing: OutgoingPageSnapshot,
}

struct DetailsExitAnim {
    target_rect: Option<Rect>,
    artwork_url: String,
    started_at: Instant,
}

pub struct CineVaultApp {
    config: AppConfig,
    db: Option<Database>,
    media_service: Option<MediaService>,
    image_cache: ImageCache,
    runtime: tokio::runtime::Runtime,
    tx: Sender<AppEvent>,
    rx: Receiver<AppEvent>,

    active_tab: ActiveTab,
    category: MediaCategory,
    pub selected_genre: MediaGenre,

    // Discover / Global search state
    search_input: String,
    active_search_query: String,
    debounce_deadline: Option<Instant>,
    discover_items: Vec<MediaItem>,
    discover_page: u32,
    discover_total_pages: u32,
    discover_loading: bool,
    discover_loading_more: bool,
    discover_error: Option<String>,
    discover_req_id: u64,
    discover_auto_fill_hops: u8,

    // Autocomplete popup state
    autocomplete_req_id: u64,
    autocomplete_items: Vec<MediaItem>,
    autocomplete_visible: bool,
    autocomplete_selected: Option<usize>,

    // Library state
    library_entries: Vec<LibraryEntry>,
    continue_watching_entries: Vec<LibraryEntry>,
    library_status_index: LibraryStatusIndex,
    library_total_count: usize,
    library_status_counts: HashMap<WatchStatus, usize>,
    library_status_filter: Option<WatchStatus>,
    library_search_query: String,
    library_sort: LibrarySort,

    // Home UI state
    hero_index: usize,
    hovered_card_id: Option<String>,
    genres_popover_open: bool,
    spotlight_enriched_keys: HashSet<String>,
    resolved_hero_backdrops: HashMap<String, Option<String>>,
    hero_backdrop_in_flight: HashSet<String>,
    recommendation_shelves: Vec<RecommendationShelf>,
    loaded_rec_signature: String,
    pending_rec_signature: Option<String>,
    rec_genre_lookup_attempted: HashSet<String>,
    rec_anime_check_attempted: HashSet<String>,

    // Inline details page & modals
    active_details: Option<DetailsViewState>,
    details_exit_anim: Option<DetailsExitAnim>,
    page_slide_transition: Option<PageSlideTransition>,
    trailer_fullscreen_owned: bool,
    details_req_id: u64,
    settings_modal: Option<SettingsModalState>,

    // Bottom status feedback
    toast: Option<StatusToast>,
    initial_load_started: bool,
    post_maximize_strip_pending: bool,
    was_minimized: bool,
    boot_started_at: Option<Instant>,
    boot_config: BootConfig,

    // In-app updater
    update_status: UpdateStatus,
    last_update_check: Option<String>,
    is_portable: bool,
    active_update_modal: Option<UpdateModalState>,
    deferred_whats_new: Option<PendingWhatsNew>,
    deferred_update_available: Option<ReleaseInfo>,
    update_download_cancel: Option<Arc<AtomicBool>>,
    updater_state: UpdaterPersistedState,
    needs_whats_new_tag_fetch: bool,

    // Google Drive cloud sync
    drive_connected: bool,
    drive_connecting: bool,
    drive_sync_in_progress: bool,
    drive_sync_pending_rerun: bool,
    drive_sync_debounce_deadline: Option<Instant>,
    drive_last_synced: Option<String>,
    drive_account_email: Option<String>,
    drive_sync_error: Option<String>,
}

fn paint_cinevault_brand_lockup(
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    font_size: f32,
) -> egui::Response {
    let logo_size = 26.0_f32;
    let gap = 8.0_f32;

    let font_id = egui::FontId::new(font_size, theme::brand_bold_font_family());
    let mut brand_job = egui::text::LayoutJob::default();
    brand_job.append(
        "CINE",
        0.0,
        egui::TextFormat {
            font_id: font_id.clone(),
            color: theme::TEXT_PRIMARY,
            extra_letter_spacing: 0.6,
            ..Default::default()
        },
    );
    brand_job.append(
        "VAULT",
        0.0,
        egui::TextFormat {
            font_id,
            color: theme::PRIMARY,
            extra_letter_spacing: 0.6,
            ..Default::default()
        },
    );
    let galley = ui.painter().layout_job(brand_job);

    let total_w = logo_size + gap + galley.size().x;
    let total_h = logo_size.max(galley.size().y);
    let (lockup_rect, resp) = ui.allocate_exact_size(vec2(total_w, total_h), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);

    let logo_rect = Rect::from_min_size(
        Pos2::new(lockup_rect.left(), lockup_rect.center().y - logo_size * 0.5),
        vec2(logo_size, logo_size),
    );
    if let Some(tex) = boot_splash::cinevault_logo_texture(ctx) {
        ui.painter().image(
            tex.id(),
            logo_rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        boot_splash::paint_fallback_logo_emblem(
            ui.painter(),
            logo_rect.center(),
            logo_size * 0.5,
            1.0,
        );
    }

    let text_pos = Pos2::new(
        logo_rect.right() + gap,
        lockup_rect.center().y - galley.size().y * 0.5,
    );
    if theme::has_true_brand_bold_font(ctx) {
        ui.painter().galley(text_pos, galley, Color32::WHITE);
    } else {
        ui.painter().galley(text_pos, galley.clone(), Color32::WHITE);
        ui.painter()
            .galley(text_pos + vec2(0.6, 0.0), galley, Color32::WHITE);
    }

    resp
}

impl CineVaultApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        theme::apply_theme(&cc.egui_ctx);
        win32_frameless::register_hwnd_and_install(cc);

        let config = AppConfig::load();
        let (tx, rx) = mpsc::channel();

        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()?;

        let mut startup_error: Option<String> = None;

        let db = match Database::open(&config.db_path) {
            Ok(db) => Some(db),
            Err(err) => {
                startup_error = Some(err);
                None
            }
        };

        let media_service = match MediaService::new() {
            Ok(service) => Some(service),
            Err(err) => {
                if startup_error.is_none() {
                    startup_error = Some(err);
                }
                None
            }
        };

        let image_cache = ImageCache::new(config.image_cache_dir.clone())
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;

        let existing_drive_tokens = google_drive::load_tokens(&config.google_tokens_path)
            .ok()
            .flatten();
        let drive_connected = existing_drive_tokens.is_some();
        let drive_last_synced = existing_drive_tokens
            .as_ref()
            .map(|t| t.last_synced_at.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(|s| format_sync_timestamp_for_ui(&s));
        let drive_account_email = existing_drive_tokens
            .as_ref()
            .map(|t| t.account_email.trim().to_string())
            .filter(|s| !s.is_empty());

        let (updater_state, deferred_whats_new, needs_whats_new_tag_fetch) =
            init_startup_updater_state(&config.base_dir, updater::current_version());

        let mut app = Self {
            config,
            db,
            media_service,
            image_cache,
            runtime,
            tx,
            rx,
            active_tab: ActiveTab::Discover,
            category: MediaCategory::All,
            selected_genre: MediaGenre::All,
            search_input: String::new(),
            active_search_query: String::new(),
            debounce_deadline: None,
            discover_items: Vec::new(),
            discover_page: 1,
            discover_total_pages: 1,
            discover_loading: false,
            discover_loading_more: false,
            discover_error: None,
            discover_req_id: 0,
            discover_auto_fill_hops: 0,
            autocomplete_req_id: 0,
            autocomplete_items: Vec::new(),
            autocomplete_visible: false,
            autocomplete_selected: None,
            library_entries: Vec::new(),
            continue_watching_entries: Vec::new(),
            library_status_index: LibraryStatusIndex::default(),
            library_total_count: 0,
            library_status_counts: HashMap::new(),
            library_status_filter: None,
            library_search_query: String::new(),
            library_sort: LibrarySort::DateAdded,
            hero_index: 0,
            hovered_card_id: None,
            genres_popover_open: false,
            spotlight_enriched_keys: HashSet::new(),
            resolved_hero_backdrops: HashMap::new(),
            hero_backdrop_in_flight: HashSet::new(),
            recommendation_shelves: Vec::new(),
            loaded_rec_signature: String::new(),
            pending_rec_signature: None,
            rec_genre_lookup_attempted: HashSet::new(),
            rec_anime_check_attempted: HashSet::new(),
            active_details: None,
            details_exit_anim: None,
            page_slide_transition: None,
            trailer_fullscreen_owned: false,
            details_req_id: 0,
            settings_modal: None,
            toast: None,
            initial_load_started: false,
            post_maximize_strip_pending: false,
            was_minimized: false,
            boot_started_at: Some(Instant::now()),
            boot_config: BootConfig::default(),
            update_status: UpdateStatus::Idle,
            last_update_check: None,
            is_portable: updater::is_portable_mode(),
            active_update_modal: None,
            deferred_whats_new,
            deferred_update_available: None,
            update_download_cancel: None,
            updater_state,
            needs_whats_new_tag_fetch,
            drive_connected,
            drive_connecting: false,
            drive_sync_in_progress: false,
            drive_sync_pending_rerun: false,
            drive_sync_debounce_deadline: None,
            drive_last_synced,
            drive_account_email,
            drive_sync_error: None,
        };

        app.refresh_library();
        if let Some(err) = startup_error {
            app.set_toast(err, true);
        }

        Ok(app)
    }

    fn set_toast(&mut self, msg: impl Into<String>, is_error: bool) {
        let now = Instant::now();
        self.toast = Some(StatusToast {
            message: msg.into(),
            is_error,
            created_at: now,
            expires_at: now + Duration::from_millis(3200),
        });
    }

    fn refresh_library(&mut self) {
        let mut err_msg: Option<String> = None;
        if let Some(ref db) = self.db {
            match db.list_entries(
                self.library_status_filter,
                &self.library_search_query,
                self.library_sort,
            ) {
                Ok(entries) => self.library_entries = entries,
                Err(e) => err_msg = Some(e),
            }

            if let Ok(mut watching) =
                db.list_entries(Some(WatchStatus::Watching), "", LibrarySort::DateAdded)
            {
                watching.sort_by(|a, b| b.date_updated.cmp(&a.date_updated));
                let keys_changed = watching.len() != self.continue_watching_entries.len()
                    || watching
                        .iter()
                        .zip(self.continue_watching_entries.iter())
                        .any(|(a, b)| a.unique_key() != b.unique_key());
                let changed = keys_changed
                    || watching
                        .iter()
                        .zip(self.continue_watching_entries.iter())
                        .any(|(a, b)| a.date_updated != b.date_updated || a.genres != b.genres);
                if changed {
                    self.rec_genre_lookup_attempted.clear();
                }
                if keys_changed {
                    self.rec_anime_check_attempted.clear();
                }
                self.continue_watching_entries = watching;
            }

            if let Ok(index) = db.status_index() {
                self.library_status_index = index;
            }

            if let Ok((total, counts)) = db.counts_by_status() {
                self.library_total_count = total;
                self.library_status_counts = counts;
            }
        }
        if let Some(err) = err_msg {
            self.set_toast(err, true);
        }
    }

    fn start_imdb_ratings_sync_if_needed(&mut self, ctx: &egui::Context) {
        let needs_sync = self
            .db
            .as_ref()
            .and_then(|db| db.needs_imdb_ratings_sync().ok())
            .unwrap_or(false);
        if !needs_sync {
            return;
        }
        let Some(service) = self.media_service.clone() else {
            return;
        };
        let db_path = self.config.db_path.clone();
        let tx = self.tx.clone();
        let ctx_clone = ctx.clone();

        self.runtime.spawn(async move {
            let result = service.sync_imdb_ratings(&db_path).await;
            let _ = tx.send(AppEvent::ImdbRatingsSynced { result });
            ctx_clone.request_repaint();
        });
    }

    fn has_blocking_modal(&self) -> bool {
        self.settings_modal.is_some() || self.active_update_modal.is_some()
    }

    fn start_whats_new_tag_fetch(&mut self, ctx: &egui::Context) {
        let tx = self.tx.clone();
        let ctx_clone = ctx.clone();
        let ver = updater::current_version().to_string();

        self.runtime.spawn(async move {
            let notes = match updater::fetch_release_by_tag(&ver).await {
                Ok(Some(info)) => Some(PendingWhatsNew::from_release(&info)),
                _ => None,
            };
            let _ = tx.send(AppEvent::WhatsNewNotesLoaded(notes));
            ctx_clone.request_repaint();
        });
    }

    fn start_update_check(&mut self, ctx: &egui::Context, silent: bool) {
        if matches!(
            self.update_status,
            UpdateStatus::Checking | UpdateStatus::Downloading { .. }
        ) {
            return;
        }
        self.update_status = UpdateStatus::Checking;
        let is_portable = self.is_portable;
        let tx = self.tx.clone();
        let ctx_clone = ctx.clone();

        self.runtime.spawn(async move {
            let result = updater::check_for_updates(is_portable).await;
            let _ = tx.send(AppEvent::UpdateCheckFinished { silent, result });
            ctx_clone.request_repaint();
        });
    }

    fn start_update_download(&mut self, ctx: &egui::Context, info: ReleaseInfo) {
        if matches!(self.update_status, UpdateStatus::Downloading { .. }) {
            return;
        }
        let cancel_flag = Arc::new(AtomicBool::new(false));
        self.update_download_cancel = Some(cancel_flag.clone());
        self.update_status = UpdateStatus::Downloading {
            info: info.clone(),
            downloaded_bytes: 0,
            total_bytes: info.asset_size_bytes,
        };
        self.active_update_modal = Some(UpdateModalState::Downloading {
            info: info.clone(),
            downloaded_bytes: 0,
            total_bytes: info.asset_size_bytes,
        });
        self.settings_modal = None;
        let tx = self.tx.clone();
        let ctx_clone = ctx.clone();

        self.runtime.spawn(async move {
            let outcome =
                updater::download_update(info, tx.clone(), ctx_clone.clone(), cancel_flag).await;
            match outcome {
                Ok(DownloadOutcome::Completed(info, local_path)) => {
                    let _ = tx.send(AppEvent::UpdateDownloadFinished {
                        result: Ok((info, local_path)),
                    });
                }
                Ok(DownloadOutcome::Cancelled) => {
                    let _ = tx.send(AppEvent::UpdateDownloadCancelled);
                }
                Err(err) => {
                    let _ = tx.send(AppEvent::UpdateDownloadFinished { result: Err(err) });
                }
            }
            ctx_clone.request_repaint();
        });
    }

    fn schedule_google_drive_sync(&mut self, ctx: &egui::Context) {
        if !self.config.google_drive_auto_sync || !self.drive_connected {
            return;
        }
        self.drive_sync_debounce_deadline = Some(Instant::now() + Duration::from_millis(3500));
        ctx.request_repaint_after(Duration::from_millis(3550));
    }

    fn process_drive_sync_debounce(&mut self, ctx: &egui::Context) {
        if let Some(deadline) = self.drive_sync_debounce_deadline {
            let now = Instant::now();
            if now >= deadline {
                self.drive_sync_debounce_deadline = None;
                if self.drive_sync_in_progress {
                    self.drive_sync_pending_rerun = true;
                } else {
                    self.start_google_drive_sync(ctx, false);
                }
            } else {
                let remaining = deadline.saturating_duration_since(now);
                ctx.request_repaint_after(remaining.min(Duration::from_millis(500)));
            }
        }
    }

    fn start_google_drive_connect(
        &mut self,
        ctx: &egui::Context,
        client_id: String,
        client_secret: String,
    ) {
        if self.drive_connecting {
            return;
        }
        self.drive_connecting = true;
        self.drive_sync_error = None;
        let tokens_path = self.config.google_tokens_path.clone();
        let tx = self.tx.clone();
        let ctx_clone = ctx.clone();

        self.runtime.spawn(async move {
            let result =
                google_drive::connect_google_drive(&client_id, &client_secret, &tokens_path).await;
            let _ = tx.send(AppEvent::GoogleDriveConnected { result });
            ctx_clone.request_repaint();
        });
    }

    fn start_google_drive_sync(&mut self, ctx: &egui::Context, manual: bool) {
        if self.drive_sync_in_progress {
            if !manual {
                self.drive_sync_pending_rerun = true;
            }
            return;
        }
        if !self.drive_connected || !self.config.google_tokens_path.exists() {
            self.drive_connected = false;
            if manual {
                self.set_toast("Connect Google Drive in Settings first.", true);
            }
            return;
        }

        self.drive_sync_in_progress = true;
        self.drive_sync_error = None;
        let client_id = self.config.google_client_id.clone();
        let client_secret = self.config.google_client_secret.clone();
        let tokens_path = self.config.google_tokens_path.clone();
        let db_path = self.config.db_path.clone();
        let tx = self.tx.clone();
        let ctx_clone = ctx.clone();

        self.runtime.spawn(async move {
            let result = google_drive::sync_library_with_drive(
                &client_id,
                &client_secret,
                &tokens_path,
                &db_path,
            )
            .await;
            let _ = tx.send(AppEvent::GoogleDriveSynced { manual, result });
            ctx_clone.request_repaint();
        });
    }

    fn disconnect_google_drive(&mut self) {
        match google_drive::delete_tokens(&self.config.google_tokens_path) {
            Ok(()) => {
                self.drive_connected = false;
                self.drive_connecting = false;
                self.drive_sync_pending_rerun = false;
                self.drive_sync_debounce_deadline = None;
                self.drive_last_synced = None;
                self.drive_account_email = None;
                self.drive_sync_error = None;
                self.set_toast("Disconnected from Google Drive.", false);
            }
            Err(err) => {
                self.drive_sync_error = Some(err.clone());
                self.set_toast(err, true);
            }
        }
    }

    fn sync_active_details_from_db(&mut self) {
        let (Some(details), Some(db)) = (&mut self.active_details, &self.db) else {
            return;
        };
        match db.get_by_identity(
            &details.item.imdb_id,
            details.item.tmdb_id,
            &details.item.media_type,
        ) {
            Ok(Some(entry)) => {
                details.in_library = true;
                details.status = entry.status;
                details.personal_rating = entry.personal_rating;
                details.current_season = entry.current_season;
                details.current_episode = entry.current_episode;
                details.personal_notes = entry.personal_notes;
                details.date_added = entry.date_added;
                details.paused_at_seconds = entry.paused_at_seconds;
                details.timestamp_input = format_timestamp(entry.paused_at_seconds);
            }
            Ok(None) => {
                details.in_library = false;
            }
            Err(_) => {}
        }
    }

    fn start_discover_or_search(&mut self, ctx: &egui::Context, page: u32, append: bool) {
        let Some(service) = self.media_service.clone() else {
            self.discover_error = Some("HTTP client failed to initialize.".to_string());
            return;
        };

        self.discover_req_id = self.discover_req_id.wrapping_add(1);
        let req_id = self.discover_req_id;
        let tmdb_key = self.config.tmdb_api_key.clone();
        let omdb_key = self.config.omdb_api_key.clone();
        let db_path = self.config.db_path.clone();
        let category = self.category;
        let genre = self.selected_genre;
        let query = self.active_search_query.trim().to_string();
        let tx = self.tx.clone();
        let ctx_clone = ctx.clone();

        self.discover_error = None;
        if append {
            self.discover_loading_more = true;
        } else {
            self.discover_loading = true;
            self.discover_auto_fill_hops = 0;
        }

        self.runtime.spawn(async move {
            if query.is_empty() {
                let result = service
                    .discover_with_genre(category, genre, page, &tmdb_key, &db_path)
                    .await;
                let _ = tx.send(AppEvent::DiscoverLoaded {
                    req_id,
                    append,
                    result,
                });
            } else {
                let result = service
                    .search_with_genre(&query, category, genre, page, &omdb_key, &tmdb_key, &db_path)
                    .await;
                let _ = tx.send(AppEvent::SearchLoaded {
                    req_id,
                    append,
                    result,
                });
            }
            ctx_clone.request_repaint();
        });
    }

    fn maybe_auto_top_up_discover(&mut self, ctx: &egui::Context) {
        if self.active_tab != ActiveTab::Discover
            || self.discover_loading
            || self.discover_loading_more
            || self.discover_page >= self.discover_total_pages
            || self.discover_auto_fill_hops >= 2
            || self.discover_error.is_some()
        {
            return;
        }
        let visible_count = self
            .discover_items
            .iter()
            .filter(|item| !self.library_status_index.is_completed(item))
            .count();
        if visible_count < 12 {
            self.discover_auto_fill_hops = self.discover_auto_fill_hops.saturating_add(1);
            let next_page = self.discover_page.saturating_add(1);
            self.start_discover_or_search(ctx, next_page, true);
        }
    }

    fn start_autocomplete(&mut self, ctx: &egui::Context, query: String) {
        if query.trim().len() < 2 {
            self.autocomplete_items.clear();
            self.autocomplete_visible = false;
            self.autocomplete_selected = None;
            return;
        }

        let Some(service) = self.media_service.clone() else {
            return;
        };

        self.autocomplete_req_id = self.autocomplete_req_id.wrapping_add(1);
        let req_id = self.autocomplete_req_id;
        let tmdb_key = self.config.tmdb_api_key.clone();
        let db_path = self.config.db_path.clone();
        let category = self.category;
        let genre = self.selected_genre;
        let tx = self.tx.clone();
        let ctx_clone = ctx.clone();

        self.runtime.spawn(async move {
            let result = service
                .autocomplete(&query, category, genre, &tmdb_key, &db_path)
                .await;
            let _ = tx.send(AppEvent::AutocompleteLoaded {
                req_id,
                query,
                result,
            });
            ctx_clone.request_repaint();
        });
    }

    fn details_artwork_url(item: &MediaItem) -> String {
        if !item.poster_path.trim().is_empty() {
            item.poster_path.trim().to_string()
        } else {
            item.backdrop_path.trim().to_string()
        }
    }

    fn close_active_details(&mut self) {
        if let Some(mut details) = self.active_details.take() {
            details.close_trailer();
            let artwork_url = Self::details_artwork_url(&details.item);
            self.details_exit_anim = Some(DetailsExitAnim {
                target_rect: details.origin_rect,
                artwork_url,
                started_at: Instant::now(),
            });
        }
    }

    fn open_details(&mut self, ctx: &egui::Context, item: MediaItem) {
        self.close_active_details();
        self.details_exit_anim = None;
        let origin_rect = crate::ui::details_modal::take_details_origin_rect(ctx).or_else(|| {
            ctx.input(|i| i.pointer.latest_pos())
                .map(|pos| Rect::from_center_size(pos, vec2(190.0, 272.0)))
        });
        let existing = self.db.as_ref().and_then(|db| {
            db.get_by_identity(&item.imdb_id, item.tmdb_id, &item.media_type)
                .ok()
                .flatten()
        });

        let mut details = DetailsViewState::from_media_item(item.clone(), existing.as_ref());
        details.origin_rect = origin_rect;
        let backdrop_key = hero_backdrop_identity_key(&details.item);
        details.resolved_hero_backdrop = self.resolved_hero_backdrops.get(&backdrop_key).cloned();

        let Some(service) = self.media_service.clone() else {
            details.is_loading_details = false;
            self.active_details = Some(details);
            return;
        };

        let merged_item = details.item.clone();
        self.active_details = Some(details);
        self.maybe_resolve_hero_backdrops(ctx, &[merged_item.clone()]);
        self.details_req_id = self.details_req_id.wrapping_add(1);
        let req_id = self.details_req_id;
        let tmdb_key = self.config.tmdb_api_key.clone();
        let omdb_key = self.config.omdb_api_key.clone();
        let region = self.config.region.clone();
        let db_path = self.config.db_path.clone();
        let tx = self.tx.clone();
        let ctx_clone = ctx.clone();

        self.runtime.spawn(async move {
            service
                .load_details_progressive(
                    merged_item,
                    &tmdb_key,
                    &omdb_key,
                    &region,
                    &db_path,
                    req_id,
                    &tx,
                    &ctx_clone,
                )
                .await;
        });
    }

    fn drain_events(&mut self, ctx: &egui::Context) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                AppEvent::DiscoverLoaded {
                    req_id,
                    append,
                    result,
                }
                | AppEvent::SearchLoaded {
                    req_id,
                    append,
                    result,
                } => {
                    if req_id != self.discover_req_id {
                        continue;
                    }
                    self.discover_loading = false;
                    self.discover_loading_more = false;
                    match result {
                        Ok(paginated) => {
                            self.discover_error = None;
                            self.discover_page = paginated.page;
                            self.discover_total_pages = paginated.total_pages;
                            if append {
                                for new_item in paginated.items {
                                    let new_key = new_item.unique_key();
                                    let exists = self
                                        .discover_items
                                        .iter()
                                        .any(|it| it.unique_key() == new_key);
                                    if !exists {
                                        self.discover_items.push(new_item);
                                    }
                                }
                            } else {
                                self.discover_items = paginated.items;
                            }
                            self.maybe_auto_top_up_discover(ctx);
                            self.maybe_enrich_spotlight_hero(ctx);
                        }
                        Err(err) => {
                            self.discover_error = Some(err);
                        }
                    }
                }
                AppEvent::AutocompleteLoaded {
                    req_id,
                    query,
                    result,
                } => {
                    if req_id != self.autocomplete_req_id {
                        continue;
                    }
                    if self.search_input.trim() != query.trim() {
                        continue;
                    }
                    if let Ok(items) = result {
                        self.autocomplete_visible =
                            self.active_tab == ActiveTab::Discover && !items.is_empty();
                        self.autocomplete_items = items;
                        self.autocomplete_selected = None;
                    }
                }
                AppEvent::DetailsLoaded {
                    req_id,
                    is_final,
                    result,
                } => {
                    if req_id != self.details_req_id {
                        continue;
                    }
                    let mut should_refresh_lib = false;
                    if let Some(ref mut details) = self.active_details {
                        match result {
                            Ok(full_item) => {
                                details.apply_loaded_details(full_item.clone(), is_final);
                                if is_final
                                    || (details.in_library && !full_item.imdb_id.trim().is_empty())
                                {
                                    if let Some(ref db) = self.db {
                                        if let Ok(Some(_)) =
                                            db.backfill_metadata_if_present(&full_item)
                                        {
                                            should_refresh_lib = true;
                                        }
                                    }
                                }
                            }
                            Err(err) => {
                                details.is_loading_details = false;
                                details.details_error = Some(err);
                            }
                        }
                    }
                    if should_refresh_lib {
                        self.refresh_library();
                        self.maybe_auto_top_up_discover(ctx);
                    }
                }
                AppEvent::SpotlightEnriched { item } => {
                    let target_key = item.unique_key();
                    for existing in &mut self.discover_items {
                        if existing.unique_key() == target_key {
                            if existing.overview.trim().is_empty() && !item.overview.trim().is_empty()
                            {
                                existing.overview = item.overview.clone();
                            }
                            if existing.tagline.trim().is_empty() && !item.tagline.trim().is_empty()
                            {
                                existing.tagline = item.tagline.clone();
                            }
                            if existing.backdrop_path.trim().is_empty()
                                && !item.backdrop_path.trim().is_empty()
                            {
                                existing.backdrop_path = item.backdrop_path.clone();
                            }
                            if existing.genres.is_empty() && !item.genres.is_empty() {
                                existing.genres = item.genres.clone();
                            }
                        }
                    }
                }
                AppEvent::HeroBackdropResolved { identity_key, url } => {
                    self.hero_backdrop_in_flight.remove(&identity_key);
                    self.resolved_hero_backdrops
                        .insert(identity_key.clone(), url.clone());
                    if let Some(ref bg_url) = url {
                        let _ = self.image_cache.get_or_request_with_size(
                            ctx,
                            "w1280",
                            bg_url,
                            &self.runtime,
                            &self.tx,
                        );
                    }
                    if let Some(ref mut details) = self.active_details {
                        if hero_backdrop_identity_key(&details.item) == identity_key {
                            details.resolved_hero_backdrop = Some(url);
                        }
                    }
                }
                AppEvent::AnchorAnimeDetected {
                    imdb_id,
                    tmdb_id,
                    media_type,
                    is_anime,
                } => {
                    if let Some(ref db) = self.db {
                        let _ = db.set_entry_is_anime(&imdb_id, tmdb_id, &media_type, is_anime);
                    }
                    let matches_target = |it: &MediaItem| -> bool {
                        if !imdb_id.trim().is_empty() && !it.imdb_id.trim().is_empty() {
                            it.imdb_id.eq_ignore_ascii_case(imdb_id.trim())
                        } else {
                            tmdb_id > 0 && it.tmdb_id == tmdb_id && it.media_type == media_type
                        }
                    };
                    for existing in &mut self.discover_items {
                        if matches_target(existing) {
                            existing.is_anime = is_anime;
                        }
                    }
                    if let Some(ref mut details) = self.active_details {
                        if matches_target(&details.item) {
                            details.item.is_anime = is_anime;
                        }
                    }
                    self.refresh_library();
                    self.loaded_rec_signature.clear();
                    self.pending_rec_signature = None;
                    self.maybe_refresh_recommendations(ctx);
                }
                AppEvent::RecommendationsLoaded { signature, shelves } => {
                    if self.pending_rec_signature.as_deref() == Some(signature.as_str())
                        || self.pending_rec_signature.is_none()
                    {
                        self.pending_rec_signature = None;
                        self.recommendation_shelves = shelves;
                        let current_groups = derive_recommendation_groups(
                            &self.continue_watching_entries,
                            &self.discover_items,
                            &self.library_status_index,
                            self.hero_index,
                            self.category,
                        );
                        let current_sig = compute_rec_signature(&current_groups, self.category);
                        self.loaded_rec_signature = if current_sig.is_empty() {
                            signature
                        } else {
                            current_sig
                        };
                    }
                }
                AppEvent::ImageReady { cache_key, result } => {
                    self.image_cache.on_image_ready(ctx, cache_key, result);
                }
                AppEvent::ImdbRatingsSynced { result } => match result {
                    Ok(count) => {
                        hydrate_items_from_ratings_db(
                            &mut self.discover_items,
                            &self.config.db_path,
                        );
                        hydrate_items_from_ratings_db(
                            &mut self.autocomplete_items,
                            &self.config.db_path,
                        );
                        if let Some(ref mut details) = self.active_details {
                            let slice = std::slice::from_mut(&mut details.item);
                            hydrate_items_from_ratings_db(slice, &self.config.db_path);
                        }
                        self.set_toast(format!("Synced {count} IMDb ratings."), false);
                    }
                    Err(err) => {
                        self.set_toast(format!("IMDb ratings dataset sync skipped: {err}"), true);
                    }
                },
                AppEvent::UpdateCheckFinished { silent, result } => {
                    self.last_update_check = Some(chrono::Local::now().format("%H:%M").to_string());
                    match result {
                        Ok(Some(info)) => {
                            let ver = info.version.clone();
                            self.update_status = UpdateStatus::Available(info.clone());
                            if silent {
                                let skipped = self.updater_state.skipped_version.as_deref()
                                    == Some(ver.as_str());
                                if !skipped {
                                    let whats_new_active_or_pending = self.deferred_whats_new.is_some()
                                        || matches!(
                                            self.active_update_modal,
                                            Some(UpdateModalState::WhatsNew(_))
                                        );
                                    if whats_new_active_or_pending
                                        || self.active_update_modal.is_some()
                                        || self.settings_modal.is_some()
                                    {
                                        self.deferred_update_available = Some(info);
                                    } else {
                                        self.active_update_modal =
                                            Some(UpdateModalState::Available(info));
                                    }
                                }
                            } else {
                                self.settings_modal = None;
                                self.active_update_modal =
                                    Some(UpdateModalState::Available(info));
                            }
                        }
                        Ok(None) => {
                            self.update_status = UpdateStatus::UpToDate;
                            if !silent {
                                self.set_toast("CineVault is up to date.", false);
                            }
                        }
                        Err(err) => {
                            if silent {
                                self.update_status = UpdateStatus::Idle;
                            } else {
                                self.update_status = UpdateStatus::Error(err.clone());
                                self.set_toast(format!("Update check failed: {err}"), true);
                            }
                        }
                    }
                }
                AppEvent::UpdateDownloadProgress {
                    downloaded_bytes,
                    total_bytes,
                } => {
                    if let UpdateStatus::Downloading {
                        downloaded_bytes: ref mut dl,
                        total_bytes: ref mut total,
                        ..
                    } = self.update_status
                    {
                        *dl = downloaded_bytes;
                        if total_bytes > 0 {
                            *total = total_bytes;
                        }
                    }
                    if let Some(UpdateModalState::Downloading {
                        downloaded_bytes: ref mut dl,
                        total_bytes: ref mut total,
                        ..
                    }) = self.active_update_modal
                    {
                        *dl = downloaded_bytes;
                        if total_bytes > 0 {
                            *total = total_bytes;
                        }
                    }
                }
                AppEvent::UpdateDownloadCancelled => {
                    self.update_download_cancel = None;
                    if let UpdateStatus::Downloading { info, .. } = self.update_status.clone() {
                        self.update_status = UpdateStatus::Available(info);
                    }
                    if matches!(
                        self.active_update_modal,
                        Some(UpdateModalState::Downloading { .. })
                    ) {
                        self.active_update_modal = None;
                    }
                }
                AppEvent::UpdateDownloadFinished { result } => {
                    self.update_download_cancel = None;
                    match result {
                        Ok((info, local_path)) => {
                            self.active_update_modal =
                                Some(UpdateModalState::Installing(info.clone()));
                            if let Err(err) = updater::launch_installer_and_exit(
                                &info,
                                &local_path,
                                &self.config.base_dir,
                                ctx,
                            ) {
                                self.active_update_modal = None;
                                self.update_status =
                                    UpdateStatus::ReadyToInstall { info, local_path };
                                self.set_toast(err, true);
                            }
                        }
                        Err(err) => {
                            self.active_update_modal = None;
                            self.update_status = UpdateStatus::Error(err.clone());
                            self.set_toast(format!("Update download failed: {err}"), true);
                        }
                    }
                }
                AppEvent::WhatsNewNotesLoaded(maybe_notes) => {
                    if let Some(notes) = maybe_notes {
                        if self.boot_started_at.is_none()
                            && self.active_update_modal.is_none()
                            && self.settings_modal.is_none()
                        {
                            self.active_update_modal = Some(UpdateModalState::WhatsNew(notes));
                        } else {
                            self.deferred_whats_new = Some(notes);
                        }
                    } else {
                        self.updater_state.last_seen_version =
                            Some(updater::current_version().to_string());
                        let _ = updater::save_updater_state(
                            &self.config.base_dir,
                            &self.updater_state,
                        );
                    }
                }
                AppEvent::GoogleDriveConnected { result } => {
                    self.drive_connecting = false;
                    match result {
                        Ok(tokens) => {
                            self.drive_connected = true;
                            self.drive_account_email = (!tokens.account_email.trim().is_empty())
                                .then_some(tokens.account_email);
                            self.drive_sync_error = None;
                            self.set_toast("Connected to Google Drive. Syncing...", false);
                            self.start_google_drive_sync(ctx, true);
                        }
                        Err(err) => {
                            self.drive_sync_error = Some(err.clone());
                            self.set_toast(format!("Google Drive connection failed: {err}"), true);
                        }
                    }
                }
                AppEvent::GoogleDriveSynced { manual, result } => {
                    self.drive_sync_in_progress = false;
                    match result {
                        Ok(summary) => {
                            self.drive_last_synced =
                                Some(format_sync_timestamp_for_ui(&summary.synced_at));
                            if !summary.account_email.trim().is_empty() {
                                self.drive_account_email = Some(summary.account_email);
                            }
                            self.drive_sync_error = None;
                            if summary.pulled_updates > 0 || summary.applied_deletes > 0 {
                                self.refresh_library();
                                self.sync_active_details_from_db();
                                self.maybe_auto_top_up_discover(ctx);
                                self.maybe_enrich_spotlight_hero(ctx);
                            }
                            if manual || summary.pulled_updates > 0 || summary.applied_deletes > 0 {
                                self.set_toast("Google Drive synced", false);
                            } else {
                                self.set_toast("Google Drive synced", false);
                            }
                        }
                        Err(err) => {
                            self.drive_sync_error = Some(err.clone());
                            if manual {
                                self.set_toast(format!("Google Drive sync failed: {err}"), true);
                            } else {
                                self.set_toast(format!("Google Drive sync failed: {err}"), true);
                            }
                        }
                    }

                    if self.drive_sync_pending_rerun {
                        self.drive_sync_pending_rerun = false;
                        self.start_google_drive_sync(ctx, false);
                    }
                }
            }
        }
    }

    fn process_debounce(&mut self, ctx: &egui::Context) {
        if let Some(deadline) = self.debounce_deadline {
            let now = Instant::now();
            if now >= deadline {
                self.debounce_deadline = None;
                let trimmed = self.search_input.trim().to_string();

                if trimmed.len() >= 2 && self.active_tab == ActiveTab::Discover {
                    self.start_autocomplete(ctx, trimmed.clone());
                } else {
                    self.autocomplete_items.clear();
                    self.autocomplete_visible = false;
                    self.autocomplete_selected = None;
                }

                if trimmed != self.active_search_query {
                    self.active_search_query = trimmed;
                    self.start_discover_or_search(ctx, 1, false);
                }
            } else {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
        }
    }

    fn trigger_export_json(&mut self) {
        let Some(ref db) = self.db else {
            self.set_toast("Database is not initialized.", true);
            return;
        };

        let Some(path) = rfd::FileDialog::new()
            .set_title("Export CineVault Library")
            .set_file_name("cinevault_library.json")
            .add_filter("JSON Files", &["json"])
            .save_file()
        else {
            return;
        };

        match db.export_json(&path) {
            Ok(count) => self.set_toast(format!("Exported {count} titles to JSON."), false),
            Err(err) => self.set_toast(err, true),
        }
    }

    fn trigger_import_json(&mut self, ctx: &egui::Context) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Import CineVault Library JSON")
            .add_filter("JSON Files", &["json"])
            .pick_file()
        else {
            return;
        };

        let result = {
            let Some(ref mut db) = self.db else {
                self.set_toast("Database is not initialized.", true);
                return;
            };
            db.import_json(&path)
        };

        match result {
            Ok((imported, skipped)) => {
                self.refresh_library();
                self.maybe_auto_top_up_discover(ctx);
                self.schedule_google_drive_sync(ctx);
                if skipped > 0 {
                    self.set_toast(
                        format!("Imported {imported} titles ({skipped} skipped)."),
                        false,
                    );
                } else {
                    self.set_toast(format!("Imported {imported} titles from JSON."), false);
                }
            }
            Err(err) => self.set_toast(err, true),
        }
    }

    fn open_settings_modal(&mut self) {
        if let Some(ref mut details) = self.active_details {
            details.close_trailer();
        }
        let (count, bytes) = self.image_cache.disk_stats();
        self.settings_modal = Some(SettingsModalState::new(&self.config, count, bytes));
    }

    fn handle_increment_episode(
        &mut self,
        ctx: &egui::Context,
        imdb_id: &str,
        tmdb_id: i64,
        media_type: &str,
    ) {
        if let Some(ref db) = self.db {
            match db.increment_episode_by_identity(imdb_id, tmdb_id, media_type) {
                Ok(Some(updated)) => {
                    self.refresh_library();
                    self.schedule_google_drive_sync(ctx);
                    let season_max = updated.max_episodes_for_season(updated.current_season);
                    let msg = if season_max > 0 {
                        format!(
                            "{} · S{} Ep {}/{}",
                            updated.title,
                            updated.current_season,
                            updated.current_episode,
                            season_max
                        )
                    } else {
                        format!(
                            "{} · S{} Ep {}",
                            updated.title, updated.current_season, updated.current_episode
                        )
                    };
                    self.set_toast(msg, false);
                }
                Ok(None) => {}
                Err(e) => self.set_toast(e, true),
            }
        }
    }

    fn handle_set_discover_status(
        &mut self,
        ctx: &egui::Context,
        item: &MediaItem,
        status: WatchStatus,
    ) {
        if let Some(ref db) = self.db {
            let already_saved = self.library_status_index.get_for_item(item).is_some();
            match db.upsert_from_media_item(item, status) {
                Ok(saved) => {
                    self.refresh_library();
                    self.maybe_auto_top_up_discover(ctx);
                    self.schedule_google_drive_sync(ctx);
                    let msg = if status == WatchStatus::Watching
                        && saved.status == WatchStatus::WatchLater
                    {
                        if already_saved {
                            format!(
                                "Watching limit ({}) reached — moved '{}' to Watch Later",
                                crate::models::MAX_WATCHING_ITEMS,
                                item.title
                            )
                        } else {
                            format!(
                                "Watching limit ({}) reached — added '{}' to Watch Later",
                                crate::models::MAX_WATCHING_ITEMS,
                                item.title
                            )
                        }
                    } else if already_saved {
                        format!("Updated '{}' to {}", item.title, saved.status.as_str())
                    } else {
                        format!("Added '{}' as {}", item.title, saved.status.as_str())
                    };
                    self.set_toast(msg, false);
                }
                Err(e) => self.set_toast(e, true),
            }
        }
    }

    fn handle_remove_discover_item(&mut self, ctx: &egui::Context, item: &MediaItem) {
        if let Some(ref db) = self.db {
            match db.remove_entry_by_identity(&item.imdb_id, item.tmdb_id, &item.media_type) {
                Ok(_) => {
                    self.refresh_library();
                    self.maybe_auto_top_up_discover(ctx);
                    self.schedule_google_drive_sync(ctx);
                    self.set_toast(format!("Removed '{}' from library.", item.title), false);
                }
                Err(e) => self.set_toast(e, true),
            }
        }
    }

    fn current_nav_page_index(&self) -> usize {
        if self.active_tab == ActiveTab::Library {
            1
        } else {
            match self.category {
                MediaCategory::All => 0,
                MediaCategory::Movies => 2,
                MediaCategory::WebSeries => 3,
                MediaCategory::Anime => 4,
            }
        }
    }

    fn capture_outgoing_page_snapshot(&self) -> OutgoingPageSnapshot {
        match self.active_tab {
            ActiveTab::Discover => OutgoingPageSnapshot::Discover {
                category: self.category,
                selected_genre: self.selected_genre,
                active_query: self.active_search_query.clone(),
                items: self.discover_items.clone(),
                watching_entries: self.continue_watching_entries.clone(),
                recommendation_shelves: self.recommendation_shelves.clone(),
                hero_index: self.hero_index,
            },
            ActiveTab::Library => OutgoingPageSnapshot::Library {
                entries: self.library_entries.clone(),
                total_count: self.library_total_count,
                status_counts: self.library_status_counts.clone(),
                status_filter: self.library_status_filter,
                search_query: self.library_search_query.clone(),
                sort: self.library_sort,
            },
        }
    }

    fn begin_page_slide(&mut self, old_idx: usize, outgoing: OutgoingPageSnapshot) {
        let new_idx = self.current_nav_page_index();
        if new_idx != old_idx {
            let direction = if new_idx > old_idx { 1.0 } else { -1.0 };
            self.page_slide_transition = Some(PageSlideTransition {
                from_idx: old_idx,
                to_idx: new_idx,
                direction,
                started_at: Instant::now(),
                outgoing,
            });
        }
    }

    fn select_discover_category(&mut self, ctx: &egui::Context, category: MediaCategory) {
        let old_idx = self.current_nav_page_index();
        let target_idx = match category {
            MediaCategory::All => 0,
            MediaCategory::Movies => 2,
            MediaCategory::WebSeries => 3,
            MediaCategory::Anime => 4,
        };
        let outgoing = (target_idx != old_idx).then(|| self.capture_outgoing_page_snapshot());

        self.active_tab = ActiveTab::Discover;
        self.genres_popover_open = false;
        self.autocomplete_visible = false;
        self.close_active_details();

        if category == MediaCategory::All
            && self.category == MediaCategory::All
            && !self.discover_items.is_empty()
            && self.active_search_query.is_empty()
        {
            if let Some(snap) = outgoing {
                self.begin_page_slide(old_idx, snap);
            }
            self.maybe_auto_top_up_discover(ctx);
            return;
        }

        self.category = category;
        self.hero_index = 0;
        self.discover_page = 1;
        self.discover_items.clear();
        if let Some(snap) = outgoing {
            self.begin_page_slide(old_idx, snap);
        }
        self.start_discover_or_search(ctx, 1, false);
    }

    fn maybe_enrich_spotlight_hero(&mut self, ctx: &egui::Context) {
        if self.active_tab != ActiveTab::Discover || !self.active_search_query.trim().is_empty() {
            return;
        }
        let Some(service) = self.media_service.clone() else {
            return;
        };
        let visible: Vec<MediaItem> = self
            .discover_items
            .iter()
            .filter(|it| !self.library_status_index.is_completed(it))
            .take(5)
            .cloned()
            .collect();
        if visible.is_empty() {
            return;
        }
        let idx = self.hero_index.min(visible.len().saturating_sub(1));
        let target_indices: Vec<usize> = (0..visible.len())
            .map(|offset| (idx + offset) % visible.len())
            .collect();

        let tmdb_key = self.config.tmdb_api_key.clone();
        let omdb_key = self.config.omdb_api_key.clone();
        let db_path = self.config.db_path.clone();

        for &target_idx in &target_indices {
            let hero = visible[target_idx].clone();
            let key = hero.unique_key();
            if (!hero.overview.trim().is_empty() && !hero.backdrop_path.trim().is_empty())
                || self.spotlight_enriched_keys.contains(&key)
            {
                continue;
            }

            self.spotlight_enriched_keys.insert(key);
            let service_clone = service.clone();
            let tmdb_key = tmdb_key.clone();
            let omdb_key = omdb_key.clone();
            let db_path = db_path.clone();
            let tx = self.tx.clone();
            let ctx_clone = ctx.clone();

            self.runtime.spawn(async move {
                let enriched = service_clone
                    .enrich_spotlight_item(hero, &tmdb_key, &omdb_key, &db_path)
                    .await;
                let _ = tx.send(AppEvent::SpotlightEnriched { item: enriched });
                ctx_clone.request_repaint();
            });
        }

        // Resolve clean 16:9 hero backdrops for top 5 spotlight items & pre-warm active + next slide textures
        let ordered_visible: Vec<MediaItem> =
            target_indices.iter().map(|&i| visible[i].clone()).collect();
        self.maybe_resolve_hero_backdrops(ctx, &ordered_visible);
        self.prewarm_spotlight_slide_textures(ctx, &ordered_visible);
    }

    fn maybe_resolve_hero_backdrops(&mut self, ctx: &egui::Context, items: &[MediaItem]) {
        let Some(service) = self.media_service.clone() else {
            return;
        };
        let tmdb_key = self.config.tmdb_api_key.clone();
        let cache_dir = self.config.image_cache_dir.clone();

        for item in items {
            let identity_key = hero_backdrop_identity_key(item);
            if self.resolved_hero_backdrops.contains_key(&identity_key)
                || !self.hero_backdrop_in_flight.insert(identity_key.clone())
            {
                continue;
            }
            let service_clone = service.clone();
            let item_clone = item.clone();
            let tmdb_key = tmdb_key.clone();
            let cache_dir = cache_dir.clone();
            let tx = self.tx.clone();
            let ctx_clone = ctx.clone();

            self.runtime.spawn(async move {
                let url = service_clone
                    .resolve_clean_hero_backdrop(&item_clone, &tmdb_key, &cache_dir)
                    .await;
                let _ = tx.send(AppEvent::HeroBackdropResolved { identity_key, url });
                ctx_clone.request_repaint();
            });
        }
    }

    fn prewarm_spotlight_slide_textures(&mut self, ctx: &egui::Context, ordered_items: &[MediaItem]) {
        for item in ordered_items.iter().take(2) {
            let key = hero_backdrop_identity_key(item);
            let resolved_url = match self.resolved_hero_backdrops.get(&key) {
                Some(Some(url)) => Some(url.as_str()),
                Some(None) => None,
                None => has_distinct_backdrop(&item.backdrop_path, &item.poster_path)
                    .then_some(item.backdrop_path.trim()),
            };
            if let Some(url) = resolved_url {
                let _ = self.image_cache.get_or_request_with_size(
                    ctx,
                    "w1280",
                    url,
                    &self.runtime,
                    &self.tx,
                );
            } else if !item.poster_path.trim().is_empty() {
                let _ = self.image_cache.get_or_request_ambient_blur(
                    ctx,
                    "w500",
                    &item.poster_path,
                    &self.runtime,
                    &self.tx,
                );
            }
        }
    }

    fn maybe_refresh_recommendations(&mut self, ctx: &egui::Context) {
        if self.active_tab != ActiveTab::Discover
            || !self.active_search_query.trim().is_empty()
            || self.selected_genre != MediaGenre::All
        {
            return;
        }

        let groups = derive_recommendation_groups(
            &self.continue_watching_entries,
            &self.discover_items,
            &self.library_status_index,
            self.hero_index,
            self.category,
        );

        if groups.is_empty() {
            if !self.discover_loading {
                self.recommendation_shelves.clear();
                self.loaded_rec_signature.clear();
                self.pending_rec_signature = None;
            }
            return;
        }

        let signature = compute_rec_signature(&groups, self.category);
        if signature == self.loaded_rec_signature
            || self.pending_rec_signature.as_deref() == Some(signature.as_str())
        {
            return;
        }

        let Some(service) = self.media_service.clone() else {
            return;
        };

        // Reset transient lookup tracking when the signature changes so failed anchors can retry.
        if self.loaded_rec_signature != signature {
            self.rec_genre_lookup_attempted.clear();
        }

        let all_watching_anchors: Vec<MediaItem> = self
            .continue_watching_entries
            .iter()
            .map(LibraryEntry::to_media_item)
            .collect();

        let mut plan = Vec::with_capacity(groups.len());
        for group in groups {
            let mut anchor_plans = Vec::with_capacity(group.anchors.len());
            for anchor in group.anchors {
                let genres = resolve_anchor_genres_sync(&anchor);
                let key = anchor.unique_key();
                let should_lookup =
                    genres.is_empty() && self.rec_genre_lookup_attempted.insert(key.clone());
                let should_anime_check = !anchor.is_anime
                    && (anchor.media_type == "tv"
                        || anchor.genres.iter().any(|g| {
                            g.eq_ignore_ascii_case("Animation") || g.eq_ignore_ascii_case("Anime")
                        }))
                    && self.rec_anime_check_attempted.insert(key);
                anchor_plans.push((anchor, genres, should_lookup, should_anime_check));
            }
            plan.push((group.shelf_key, group.category, group.is_hero_fallback, anchor_plans));
        }

        self.pending_rec_signature = Some(signature.clone());
        let tmdb_key = self.config.tmdb_api_key.clone();
        let omdb_key = self.config.omdb_api_key.clone();
        let db_path = self.config.db_path.clone();
        let tx = self.tx.clone();
        let ctx_clone = ctx.clone();

        self.runtime.spawn(async move {
            let mut shelves = Vec::new();
            let mut reclassified_any = false;
            for (shelf_key, category, is_hero_fallback, anchor_plans) in plan {
                let anchor_keys: Vec<String> = anchor_plans
                    .iter()
                    .map(|(a, _, _, _)| a.unique_key())
                    .collect();
                let anchor_titles: Vec<String> = anchor_plans
                    .iter()
                    .map(|(a, _, _, _)| a.title.clone())
                    .collect();

                // Scale safely for large n: resolve/fetch up to 6 most recently updated anchors
                let mut resolved_pairs: Vec<(MediaItem, Vec<MediaGenre>)> = Vec::new();
                for (idx, (anchor, initial_genres, should_lookup, should_anime_check)) in
                    anchor_plans.into_iter().enumerate()
                {
                    if idx >= 6 {
                        break;
                    }
                    let (mut resolved_anchor, genres) = if !initial_genres.is_empty() {
                        (anchor, initial_genres)
                    } else if should_lookup {
                        let enriched = service
                            .resolve_anchor_genres(anchor, &tmdb_key, &omdb_key, &db_path)
                            .await;
                        let g = resolve_anchor_genres_sync(&enriched);
                        if !enriched.genres.is_empty() {
                            let _ = tx.send(AppEvent::SpotlightEnriched {
                                item: enriched.clone(),
                            });
                        }
                        (enriched, g)
                    } else {
                        (anchor, Vec::new())
                    };
                    if should_anime_check && !resolved_anchor.is_anime {
                        if service
                            .infer_is_anime_from_metadata(&resolved_anchor, &tmdb_key, &omdb_key)
                            .await
                        {
                            resolved_anchor.is_anime = true;
                            reclassified_any = true;
                            let _ = tx.send(AppEvent::AnchorAnimeDetected {
                                imdb_id: resolved_anchor.imdb_id.clone(),
                                tmdb_id: resolved_anchor.tmdb_id,
                                media_type: resolved_anchor.media_type.clone(),
                                is_anime: true,
                            });
                        }
                    }
                    // Never drop a Watching anchor even if genre resolution returned empty
                    resolved_pairs.push((resolved_anchor, genres));
                }

                if reclassified_any {
                    ctx_clone.request_repaint();
                    return;
                }

                let shared_genre = compute_group_shared_genre(
                    &resolved_pairs
                        .iter()
                        .map(|(_, g)| g.clone())
                        .collect::<Vec<_>>(),
                );

                let heading = if is_hero_fallback {
                    if let Some(g) = shared_genre {
                        format_recommendation_heading(g, &anchor_titles[0])
                    } else {
                        format_group_recommendation_heading(&anchor_titles)
                    }
                } else {
                    format_group_recommendation_heading(&anchor_titles)
                };

                if let Ok(items) = service
                    .fetch_related_group(
                        category,
                        &resolved_pairs,
                        &all_watching_anchors,
                        &tmdb_key,
                        &db_path,
                    )
                    .await
                {
                    if !items.is_empty() {
                        shelves.push(RecommendationShelf {
                            shelf_key,
                            category,
                            anchor_keys,
                            anchor_titles,
                            genre: shared_genre,
                            heading,
                            items,
                        });
                    }
                }
            }

            let _ = tx.send(AppEvent::RecommendationsLoaded { signature, shelves });
            ctx_clone.request_repaint();
        });
    }

    fn render_brand_wordmark(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) -> egui::Response {
        let font_size = if ctx.viewport_rect().width() < 1180.0 {
            20.0
        } else {
            22.0
        };
        let brand_resp = paint_cinevault_brand_lockup(ctx, ui, font_size);
        if brand_resp.clicked() {
            self.close_active_details();
            self.select_discover_category(ctx, MediaCategory::All);
        }
        brand_resp
    }

    fn render_window_controls(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) -> Rect {
        let is_maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        let container_resp = ui.allocate_ui_with_layout(
            vec2(117.0, 32.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 0.0);

                // Subtle 1.0px vertical glass divider (height 22.0px)
                let (div_rect, _) = ui.allocate_exact_size(vec2(1.0, 22.0), Sense::hover());
                ui.painter().line_segment(
                    [
                        Pos2::new(div_rect.center().x, div_rect.top()),
                        Pos2::new(div_rect.center().x, div_rect.bottom()),
                    ],
                    Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 34)),
                );
                ui.add_space(2.0);

                let rounding = CornerRadius::same(10);

                // 1. Minimize
                let (min_rect, min_resp) =
                    ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
                let min_hov = min_resp.hovered();
                theme::paint_liquid_glass_panel(ui.painter(), min_rect, rounding, min_hov, false);
                let min_fg = if min_hov {
                    Color32::WHITE
                } else {
                    Color32::from_rgb(0xE2, 0xE8, 0xF0)
                };
                let mc = min_rect.center();
                ui.painter().line_segment(
                    [Pos2::new(mc.x - 5.0, mc.y), Pos2::new(mc.x + 5.0, mc.y)],
                    Stroke::new(1.5, min_fg),
                );
                let min_resp = min_resp
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text("Minimize");
                if min_resp.clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                }

                // 2. Maximize / Restore
                let (max_rect, max_resp) =
                    ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
                let max_hov = max_resp.hovered();
                theme::paint_liquid_glass_panel(ui.painter(), max_rect, rounding, max_hov, false);
                let max_fg = if max_hov {
                    Color32::WHITE
                } else {
                    Color32::from_rgb(0xE2, 0xE8, 0xF0)
                };
                let xc = max_rect.center();
                if is_maximized {
                    let front = Rect::from_center_size(xc + vec2(-1.4, 1.4), vec2(7.5, 7.5));
                    let back = Rect::from_center_size(xc + vec2(1.4, -1.4), vec2(7.5, 7.5));
                    ui.painter().rect_stroke(
                        front,
                        CornerRadius::same(1),
                        Stroke::new(1.3, max_fg),
                        egui::StrokeKind::Middle,
                    );
                    ui.painter().add(egui::Shape::line(
                        vec![
                            Pos2::new(back.left(), front.top()),
                            back.left_top(),
                            back.right_top(),
                            back.right_bottom(),
                            Pos2::new(front.right(), back.bottom()),
                        ],
                        Stroke::new(1.3, max_fg),
                    ));
                } else {
                    ui.painter().rect_stroke(
                        Rect::from_center_size(xc, vec2(9.5, 9.5)),
                        CornerRadius::same(1),
                        Stroke::new(1.4, max_fg),
                        egui::StrokeKind::Middle,
                    );
                }
                let max_resp = max_resp
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(if is_maximized { "Restore" } else { "Maximize" });
                if max_resp.clicked() {
                    if !is_maximized {
                        self.post_maximize_strip_pending = true;
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!is_maximized));
                }

                // 3. Close
                let (close_rect, close_resp) =
                    ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
                let close_hov = close_resp.hovered();
                if close_hov {
                    let shadow = egui::epaint::Shadow {
                        offset: [0, 4],
                        blur: 14,
                        spread: 0,
                        color: Color32::from_rgba_unmultiplied(0, 0, 0, 72),
                    };
                    ui.painter()
                        .add(egui::Shape::Rect(shadow.as_shape(close_rect, rounding)));
                    ui.painter().rect(
                        close_rect,
                        rounding,
                        Color32::from_rgba_unmultiplied(225, 29, 72, 175),
                        Stroke::new(1.0, Color32::from_rgb(0xFD, 0xA4, 0xAF)),
                        egui::StrokeKind::Inside,
                    );
                } else {
                    theme::paint_liquid_glass_panel(
                        ui.painter(),
                        close_rect,
                        rounding,
                        false,
                        false,
                    );
                }
                let close_fg = if close_hov {
                    Color32::WHITE
                } else {
                    Color32::from_rgb(0xE2, 0xE8, 0xF0)
                };
                let cc = close_rect.center();
                ui.painter().line_segment(
                    [cc + vec2(-4.5, -4.5), cc + vec2(4.5, 4.5)],
                    Stroke::new(1.5, close_fg),
                );
                ui.painter().line_segment(
                    [cc + vec2(4.5, -4.5), cc + vec2(-4.5, 4.5)],
                    Stroke::new(1.5, close_fg),
                );
                let close_resp = close_resp
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text("Close");
                if close_resp.clicked() {
                    self.close_active_details();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            },
        );
        container_resp.response.rect
    }

    fn handle_borderless_window_chrome(
        &self,
        ctx: &egui::Context,
        is_trailer_fullscreen: bool,
    ) {
        let is_maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        if is_maximized || is_trailer_fullscreen {
            return;
        }

        let screen = ctx.viewport_rect();
        ctx.layer_painter(egui::LayerId::new(
            Order::Foreground,
            egui::Id::unique("borderless_window_hairline"),
        ))
        .rect_stroke(
            screen,
            CornerRadius::ZERO,
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 22)),
            egui::StrokeKind::Inside,
        );

        if self.boot_started_at.is_some() {
            return;
        }

        let edge = 5.0_f32;
        if let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) {
            let near_left = pos.x <= screen.left() + edge;
            let near_right = pos.x >= screen.right() - edge;
            let near_top = pos.y <= screen.top() + edge;
            let near_bottom = pos.y >= screen.bottom() - edge;

            let resize = match (near_left, near_right, near_top, near_bottom) {
                (true, false, true, false) => Some((
                    egui::ResizeDirection::NorthWest,
                    CursorIcon::ResizeNwSe,
                )),
                (false, true, true, false) => Some((
                    egui::ResizeDirection::NorthEast,
                    CursorIcon::ResizeNeSw,
                )),
                (true, false, false, true) => Some((
                    egui::ResizeDirection::SouthWest,
                    CursorIcon::ResizeNeSw,
                )),
                (false, true, false, true) => Some((
                    egui::ResizeDirection::SouthEast,
                    CursorIcon::ResizeNwSe,
                )),
                (true, false, false, false) => {
                    Some((egui::ResizeDirection::West, CursorIcon::ResizeHorizontal))
                }
                (false, true, false, false) => {
                    Some((egui::ResizeDirection::East, CursorIcon::ResizeHorizontal))
                }
                (false, false, true, false) => {
                    Some((egui::ResizeDirection::North, CursorIcon::ResizeVertical))
                }
                (false, false, false, true) => {
                    Some((egui::ResizeDirection::South, CursorIcon::ResizeVertical))
                }
                _ => None,
            };

            if let Some((dir, cursor)) = resize {
                ctx.set_cursor_icon(cursor);
                if ctx.input(|i| i.pointer.primary_pressed()) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
                }
            }
        }
    }

    fn handle_header_drag_and_double_click(
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        strip_rect: Rect,
        occupied_rects: &[Rect],
        id_salt: &str,
    ) {
        let over_occupied = ctx.input(|i| {
            i.pointer
                .interact_pos()
                .is_some_and(|p| occupied_rects.iter().any(|r| r.contains(p)))
        });
        if over_occupied {
            return;
        }
        let strip_resp = ui.interact(
            strip_rect,
            egui::Id::unique(id_salt),
            Sense::click_and_drag(),
        );
        if strip_resp.drag_started() {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if strip_resp.double_clicked() {
            let is_maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!is_maximized));
        }
    }

    fn render_floating_top_bar(
        &mut self,
        ctx: &egui::Context,
        search_id: egui::Id,
    ) -> (Option<Rect>, Option<Rect>, bool) {
        let mut search_box_rect: Option<Rect> = None;
        let mut genres_btn_rect: Option<Rect> = None;
        let mut search_active = false;

        let screen = ctx.viewport_rect();
        let narrow = screen.width() < 1180.0;
        let pad_x = if narrow { 16.0_f32 } else { 26.0_f32 };
        let search_w = if narrow { 184.0_f32 } else { 280.0_f32 };
        let brand_gap = if narrow { 10.0_f32 } else { 18.0_f32 };
        let nav_capsule_pad_x = if narrow { 9_i8 } else { 12_i8 };
        let pill_pad_x = if narrow { 10_i8 } else { 14_i8 };
        let nav_pill_gap = if narrow { 4.0_f32 } else { 6.0_f32 };
        let right_gap = if narrow { 6.0_f32 } else { 8.0_f32 };
        let inner_w = (screen.width() - pad_x * 2.0).max(300.0);
        let interactive = !self.has_blocking_modal();

        let has_update_badge = matches!(
            self.update_status,
            UpdateStatus::Available(_) | UpdateStatus::ReadyToInstall { .. }
        );

        egui::Area::new(egui::Id::unique("floating_top_bar"))
            .order(Order::Middle)
            .fixed_pos(Pos2::ZERO)
            .interactable(interactive)
            .show(ctx, |ui| {
                let mut occupied_rects: Vec<Rect> = Vec::with_capacity(8);

                egui::Frame::NONE
                    .fill(Color32::TRANSPARENT)
                    .stroke(Stroke::NONE)
                    .inner_margin(Margin::symmetric(pad_x as i8, 10))
                    .show(ui, |ui| {
                        ui.set_width(inner_w);
                        ui.set_height(44.0);

                        ui.horizontal_centered(|ui| {
                            ui.set_width(inner_w);
                            ui.set_height(44.0);
                            ui.spacing_mut().item_spacing = vec2(brand_gap, 0.0);

                            // 1. Left Brand: CineVault wordmark ("Cine" #F8FAFC + "Vault" #E8B04B)
                            let brand_resp = self.render_brand_wordmark(ctx, ui);
                            occupied_rects.push(brand_resp.rect);

                            // 2. Center-Left Liquid Glass Navigation Capsule (height: 44.0px, radius: 22)
                            let nav_bg_slot = ui.painter().add(egui::Shape::Noop);
                            let nav_capsule = egui::Frame::new()
                                .fill(Color32::TRANSPARENT)
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(22))
                                .inner_margin(Margin::symmetric(nav_capsule_pad_x, 0));

                            let nav_resp = nav_capsule.show(ui, |ui| {
                                ui.set_height(44.0);
                                ui.spacing_mut().item_spacing = vec2(nav_pill_gap, 0.0);

                                let nav_items: [(&str, bool, Option<MediaCategory>); 5] = [
                                    (
                                        "Discover",
                                        self.active_tab == ActiveTab::Discover
                                            && self.category == MediaCategory::All,
                                        Some(MediaCategory::All),
                                    ),
                                    ("My Library", self.active_tab == ActiveTab::Library, None),
                                    (
                                        "Movies",
                                        self.active_tab == ActiveTab::Discover
                                            && self.category == MediaCategory::Movies,
                                        Some(MediaCategory::Movies),
                                    ),
                                    (
                                        "Web Series",
                                        self.active_tab == ActiveTab::Discover
                                            && self.category == MediaCategory::WebSeries,
                                        Some(MediaCategory::WebSeries),
                                    ),
                                    (
                                        "Anime",
                                        self.active_tab == ActiveTab::Discover
                                            && self.category == MediaCategory::Anime,
                                        Some(MediaCategory::Anime),
                                    ),
                                ];

                                ui.horizontal_centered(|ui| {
                                    ui.spacing_mut().item_spacing = vec2(nav_pill_gap, 0.0);
                                    let active_idx = nav_items
                                        .iter()
                                        .position(|(_, selected, _)| *selected)
                                        .unwrap_or(0);
                                    let active_capsule_slot = ui.painter().add(egui::Shape::Noop);
                                    let mut tab_cap_rects = [egui::Rect::NOTHING; 5];

                                    for (idx, (label, is_selected, maybe_cat)) in
                                        nav_items.into_iter().enumerate()
                                    {
                                        let pill_bg_slot = ui.painter().add(egui::Shape::Noop);
                                        let mut rt = RichText::new(label).size(13.5).color(
                                            if is_selected {
                                                Color32::WHITE
                                            } else {
                                                Color32::from_rgb(0xCB, 0xD5, 0xE1)
                                            },
                                        );
                                        if is_selected {
                                            rt = rt.strong();
                                        }
                                        let inner_resp = egui::Frame::new()
                                            .fill(Color32::TRANSPARENT)
                                            .stroke(Stroke::NONE)
                                            .corner_radius(CornerRadius::same(14))
                                            .inner_margin(Margin::symmetric(pill_pad_x, 4))
                                            .show(ui, |ui| {
                                                ui.add(
                                                    egui::Label::new(rt)
                                                        .selectable(false)
                                                        .sense(Sense::click()),
                                                )
                                            });
                                        let pill_rect = inner_resp.response.rect;
                                        let text_rect = inner_resp.inner.rect;
                                        let cap_w = (text_rect.width() + 24.0)
                                            .min(pill_rect.width() + 2.0);
                                        let cap_h = (text_rect.height() + 12.0).min(32.0);
                                        let cap_rect = egui::Rect::from_center_size(
                                            text_rect.center(),
                                            egui::vec2(cap_w, cap_h),
                                        );
                                        tab_cap_rects[idx] = cap_rect;
                                        let cap_radius =
                                            CornerRadius::same((cap_h * 0.5).round() as u8);
                                        let resp = inner_resp
                                            .inner
                                            .on_hover_cursor(CursorIcon::PointingHand);
                                        let hovered = resp.hovered();

                                        if !is_selected && hovered {
                                            ui.painter().set(
                                                pill_bg_slot,
                                                egui::Shape::rect_filled(
                                                    cap_rect,
                                                    cap_radius,
                                                    Color32::from_rgba_unmultiplied(255, 255, 255, 16),
                                                ),
                                            );
                                            ui.painter().text(
                                                resp.rect.center(),
                                                egui::Align2::CENTER_CENTER,
                                                label,
                                                egui::FontId::new(13.5, egui::FontFamily::Proportional),
                                                theme::TEXT_PRIMARY,
                                            );
                                        }
                                        if resp.clicked() {
                                            match maybe_cat {
                                                Some(cat) => self.select_discover_category(ctx, cat),
                                                None => {
                                                    let old_idx = self.current_nav_page_index();
                                                    if old_idx != 1 {
                                                        let outgoing =
                                                            self.capture_outgoing_page_snapshot();
                                                        self.active_tab = ActiveTab::Library;
                                                        self.begin_page_slide(old_idx, outgoing);
                                                    } else {
                                                        self.active_tab = ActiveTab::Library;
                                                    }
                                                    self.genres_popover_open = false;
                                                    self.autocomplete_visible = false;
                                                    self.close_active_details();
                                                }
                                            }
                                        }
                                    }

                                    let target_rect = tab_cap_rects[active_idx];
                                    let now = std::time::Instant::now();
                                    let anim_id = egui::Id::unique("nav_capsule_slide_state");
                                    let mut anim = ctx
                                        .data_mut(|d| d.get_temp::<NavCapsuleAnimState>(anim_id))
                                        .filter(|state| {
                                            (state.current_rect.center().y - target_rect.center().y)
                                                .abs()
                                                <= 4.0
                                        })
                                        .unwrap_or(NavCapsuleAnimState {
                                            target_idx: active_idx,
                                            from_rect: target_rect,
                                            current_rect: target_rect,
                                            started_at: None,
                                        });

                                    if active_idx != anim.target_idx {
                                        anim.from_rect = anim.current_rect;
                                        anim.target_idx = active_idx;
                                        anim.started_at = Some(now);
                                    }

                                    if let Some(started) = anim.started_at {
                                        let raw_t = (now
                                            .saturating_duration_since(started)
                                            .as_secs_f32()
                                            / 0.26)
                                            .clamp(0.0, 1.0);
                                        let eased = theme::ease_out_cubic(raw_t);
                                        anim.current_rect = egui::Rect::from_min_max(
                                            anim.from_rect.min.lerp(target_rect.min, eased),
                                            anim.from_rect.max.lerp(target_rect.max, eased),
                                        );
                                        if raw_t < 1.0 {
                                            ui.ctx().request_repaint();
                                        } else {
                                            anim.started_at = None;
                                            anim.current_rect = target_rect;
                                        }
                                    } else {
                                        anim.current_rect = target_rect;
                                    }

                                    ctx.data_mut(|d| d.insert_temp(anim_id, anim));

                                    let capsule_radius = CornerRadius::same(
                                        (anim.current_rect.height() * 0.5).round() as u8,
                                    );
                                    ui.painter().set(
                                        active_capsule_slot,
                                        egui::Shape::Vec(vec![
                                            egui::Shape::rect_filled(
                                                anim.current_rect,
                                                capsule_radius,
                                                theme::FROST_ACTIVE_PILL_FILL,
                                            ),
                                            egui::Shape::rect_stroke(
                                                anim.current_rect,
                                                capsule_radius,
                                                Stroke::new(1.0, theme::FROST_ACTIVE_PILL_STROKE),
                                                egui::StrokeKind::Inside,
                                            ),
                                        ]),
                                    );
                                });
                            });
                            ui.painter().set(
                                nav_bg_slot,
                                egui::Shape::Vec(theme::liquid_glass_shapes(
                                    nav_resp.response.rect,
                                    CornerRadius::same(22),
                                    false,
                                    false,
                                )),
                            );
                            occupied_rects.push(nav_resp.response.rect);

                            // 3. Right-Aligned Liquid Glass Utility & Window Cluster
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.set_height(44.0);
                                ui.spacing_mut().item_spacing = vec2(right_gap, 0.0);

                                // Window Controls (far right)
                                let win_ctrl_rect = self.render_window_controls(ctx, ui);
                                occupied_rects.push(win_ctrl_rect);

                                // Settings Gear Icon Button (38x38, radius 11)
                                let (settings_rect, settings_resp) =
                                    ui.allocate_exact_size(vec2(38.0, 38.0), Sense::click());
                                occupied_rects.push(settings_rect);
                                theme::paint_liquid_glass_panel(
                                    ui.painter(),
                                    settings_rect,
                                    CornerRadius::same(11),
                                    settings_resp.hovered(),
                                    self.settings_modal.is_some(),
                                );
                                ui.painter().text(
                                    settings_rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    "⚙",
                                    egui::FontId::new(15.5, egui::FontFamily::Proportional),
                                    Color32::WHITE,
                                );
                                let settings_resp = settings_resp
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text(format!("Settings ({})", self.config.region));
                                if has_update_badge {
                                    ui.painter().circle_filled(
                                        Pos2::new(
                                            settings_resp.rect.right() - 7.0,
                                            settings_resp.rect.top() + 7.0,
                                        ),
                                        3.5,
                                        theme::TEXT_SUCCESS,
                                    );
                                }
                                if settings_resp.clicked() {
                                    self.autocomplete_visible = false;
                                    self.genres_popover_open = false;
                                    self.open_settings_modal();
                                }

                                // Filter Funnel Icon Button (38x38, radius 11)
                                let genre_active = self.selected_genre != MediaGenre::All;
                                let (genre_rect, genre_resp) =
                                    ui.allocate_exact_size(vec2(38.0, 38.0), Sense::click());
                                occupied_rects.push(genre_rect);
                                theme::paint_liquid_glass_panel(
                                    ui.painter(),
                                    genre_rect,
                                    CornerRadius::same(11),
                                    genre_resp.hovered(),
                                    self.genres_popover_open || genre_active,
                                );
                                let gc = genre_rect.center();
                                let funnel_pts = vec![
                                    Pos2::new(gc.x - 6.5, gc.y - 5.0),
                                    Pos2::new(gc.x + 6.5, gc.y - 5.0),
                                    Pos2::new(gc.x + 1.8, gc.y + 0.5),
                                    Pos2::new(gc.x + 1.8, gc.y + 5.5),
                                    Pos2::new(gc.x - 1.8, gc.y + 4.0),
                                    Pos2::new(gc.x - 1.8, gc.y + 0.5),
                                ];
                                ui.painter().add(egui::Shape::closed_line(
                                    funnel_pts,
                                    Stroke::new(1.4, Color32::WHITE),
                                ));
                                if genre_active {
                                    ui.painter().circle_filled(
                                        Pos2::new(genre_rect.right() - 7.0, genre_rect.top() + 7.0),
                                        3.5,
                                        theme::PRIMARY,
                                    );
                                }
                                let g_resp = genre_resp
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text(if genre_active {
                                        format!("Genre: {}", self.selected_genre.label())
                                    } else {
                                        "Filter by genre".to_string()
                                    });
                                genres_btn_rect = Some(g_resp.rect);
                                if g_resp.clicked() {
                                    self.genres_popover_open = !self.genres_popover_open;
                                    self.autocomplete_visible = false;
                                }

                                // Search Pill (height 38.0, radius 19)
                                let (pill_rect, pill_resp) =
                                    ui.allocate_exact_size(vec2(search_w, 38.0), Sense::click());
                                if pill_resp.clicked() {
                                    ctx.memory_mut(|m| m.request_focus(search_id));
                                }
                                search_box_rect = Some(pill_rect);
                                occupied_rects.push(pill_rect);
                                let search_focused = ctx.memory(|m| m.has_focus(search_id));
                                let search_hovered = ctx.input(|i| {
                                    i.pointer
                                        .hover_pos()
                                        .is_some_and(|p| pill_rect.contains(p))
                                });
                                theme::paint_liquid_glass_panel(
                                    ui.painter(),
                                    pill_rect,
                                    CornerRadius::same(19),
                                    search_hovered,
                                    search_focused,
                                );

                                let pill_inner = Rect::from_min_max(
                                    Pos2::new(pill_rect.left() + 14.0, pill_rect.top()),
                                    Pos2::new(pill_rect.right() - 10.0, pill_rect.bottom()),
                                );
                                let mut pill_ui = ui.new_child(
                                    egui::UiBuilder::new()
                                        .max_rect(pill_inner)
                                        .layout(Layout::left_to_right(Align::Center)),
                                );
                                pill_ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
                                {
                                    let w = &mut pill_ui.visuals_mut().widgets;
                                    w.inactive.bg_fill = Color32::TRANSPARENT;
                                    w.inactive.weak_bg_fill = Color32::TRANSPARENT;
                                    w.inactive.bg_stroke = Stroke::NONE;
                                    w.hovered.bg_fill = Color32::TRANSPARENT;
                                    w.hovered.weak_bg_fill = Color32::TRANSPARENT;
                                    w.hovered.bg_stroke = Stroke::NONE;
                                    w.active.bg_fill = Color32::TRANSPARENT;
                                    w.active.weak_bg_fill = Color32::TRANSPARENT;
                                    w.active.bg_stroke = Stroke::NONE;
                                }

                                // Search icon
                                let (icon_r, _) =
                                    pill_ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                                let ic = icon_r.center() - vec2(1.2, 1.2);
                                pill_ui.painter().circle_stroke(
                                    ic,
                                    4.5,
                                    Stroke::new(1.4, theme::TEXT_NAV_INACTIVE),
                                );
                                pill_ui.painter().line_segment(
                                    [ic + vec2(3.2, 3.2), ic + vec2(6.2, 6.2)],
                                    Stroke::new(1.4, theme::TEXT_NAV_INACTIVE),
                                );

                                let right_badge_w = if self.search_input.is_empty() {
                                    46.0
                                } else {
                                    22.0
                                };
                                let edit_w =
                                    (pill_inner.width() - 14.0 - 8.0 - right_badge_w - 8.0)
                                        .max(60.0);
                                let search_resp = pill_ui.add(
                                    egui::TextEdit::singleline(&mut self.search_input)
                                        .id(search_id)
                                        .frame(egui::Frame::NONE)
                                        .background_color(Color32::TRANSPARENT)
                                        .align(egui::Align2::LEFT_CENTER)
                                        .desired_width(edit_w)
                                        .hint_text(
                                            RichText::new("Search")
                                                .size(13.0)
                                                .color(theme::TEXT_NAV_INACTIVE),
                                        ),
                                );
                                search_active =
                                    search_resp.has_focus() || search_resp.lost_focus();

                                if self.search_input.is_empty() {
                                    egui::Frame::new()
                                        .fill(theme::KEYCAP_FILL)
                                        .stroke(Stroke::new(1.0, theme::FROST_GLASS_STROKE))
                                        .corner_radius(CornerRadius::same(6))
                                        .inner_margin(Margin::symmetric(6, 2))
                                        .show(&mut pill_ui, |ui| {
                                            ui.label(
                                                RichText::new("Ctrl+K")
                                                    .size(11.0)
                                                    .color(theme::TEXT_HERO_EYEBROW),
                                            );
                                        });
                                } else if pill_ui
                                    .small_button("×")
                                    .on_hover_text("Clear search")
                                    .clicked()
                                {
                                    self.search_input.clear();
                                    self.debounce_deadline = None;
                                    self.autocomplete_items.clear();
                                    self.autocomplete_visible = false;
                                    self.autocomplete_selected = None;
                                    self.active_tab = ActiveTab::Discover;
                                    self.close_active_details();
                                    if !self.active_search_query.is_empty() {
                                        self.active_search_query.clear();
                                        self.hero_index = 0;
                                        self.start_discover_or_search(ctx, 1, false);
                                    }
                                }

                                if search_resp.changed() {
                                    self.active_tab = ActiveTab::Discover;
                                    self.genres_popover_open = false;
                                    self.close_active_details();
                                    if self.search_input.trim().len() < 2 {
                                        self.autocomplete_items.clear();
                                        self.autocomplete_visible = false;
                                        self.autocomplete_selected = None;
                                    }
                                    self.debounce_deadline =
                                        Some(Instant::now() + Duration::from_millis(300));
                                    ctx.request_repaint_after(Duration::from_millis(310));
                                }

                                if search_resp.has_focus() || self.autocomplete_visible {
                                    if self.autocomplete_visible
                                        && !self.autocomplete_items.is_empty()
                                    {
                                        if ctx.input(|i| i.key_pressed(Key::ArrowDown)) {
                                            let len = self.autocomplete_items.len();
                                            self.autocomplete_selected =
                                                Some(match self.autocomplete_selected {
                                                    Some(idx) => (idx + 1) % len,
                                                    None => 0,
                                                });
                                        }
                                        if ctx.input(|i| i.key_pressed(Key::ArrowUp)) {
                                            let len = self.autocomplete_items.len();
                                            self.autocomplete_selected =
                                                Some(match self.autocomplete_selected {
                                                    Some(0) | None => len - 1,
                                                    Some(idx) => idx - 1,
                                                });
                                        }
                                        if ctx.input(|i| i.key_pressed(Key::Escape)) {
                                            self.autocomplete_visible = false;
                                            self.autocomplete_selected = None;
                                        }
                                    }

                                    if search_resp.lost_focus()
                                        && ctx.input(|i| i.key_pressed(Key::Enter))
                                    {
                                        if self.autocomplete_visible {
                                            if let Some(idx) = self.autocomplete_selected {
                                                if let Some(item) =
                                                    self.autocomplete_items.get(idx).cloned()
                                                {
                                                    self.autocomplete_visible = false;
                                                    self.autocomplete_selected = None;
                                                    self.open_details(ctx, item);
                                                }
                                            } else {
                                                self.submit_search_immediately(ctx);
                                            }
                                        } else {
                                            self.submit_search_immediately(ctx);
                                        }
                                    }
                                }

                                // Subtle Top-Bar Update Pill (allows reopening after Remind me Later)
                                match self.update_status.clone() {
                                    UpdateStatus::Available(info) => {
                                        let label = format!("⬆ Update v{}", info.version);
                                        let pill_btn = egui::Button::new(
                                            RichText::new(label)
                                                .size(11.5)
                                                .strong()
                                                .color(theme::PRIMARY),
                                        )
                                        .fill(Color32::from_rgba_unmultiplied(232, 176, 75, 24))
                                        .stroke(Stroke::new(
                                            1.0,
                                            Color32::from_rgba_unmultiplied(232, 176, 75, 110),
                                        ))
                                        .corner_radius(CornerRadius::same(16))
                                        .min_size(vec2(106.0, 32.0));
                                        let up_resp = pill_btn_ui_helper(ui, pill_btn);
                                        occupied_rects.push(up_resp.rect);
                                        if up_resp.clicked() {
                                            self.genres_popover_open = false;
                                            self.autocomplete_visible = false;
                                            self.active_update_modal =
                                                Some(UpdateModalState::Available(info));
                                        }
                                    }
                                    UpdateStatus::Downloading {
                                        info,
                                        downloaded_bytes,
                                        total_bytes,
                                    } => {
                                        let pct = if total_bytes > 0 {
                                            ((downloaded_bytes as f32 / total_bytes as f32) * 100.0)
                                                .clamp(0.0, 100.0)
                                        } else {
                                            0.0
                                        };
                                        let label = format!("⬇ Updating {pct:.0}%");
                                        let pill_btn = egui::Button::new(
                                            RichText::new(label)
                                                .size(11.5)
                                                .strong()
                                                .color(theme::PRIMARY),
                                        )
                                        .fill(Color32::from_rgba_unmultiplied(232, 176, 75, 24))
                                        .stroke(Stroke::new(
                                            1.0,
                                            Color32::from_rgba_unmultiplied(232, 176, 75, 110),
                                        ))
                                        .corner_radius(CornerRadius::same(16))
                                        .min_size(vec2(108.0, 32.0));
                                        let up_resp = pill_btn_ui_helper(ui, pill_btn);
                                        occupied_rects.push(up_resp.rect);
                                        if up_resp.clicked() {
                                            self.active_update_modal =
                                                Some(UpdateModalState::Downloading {
                                                    info,
                                                    downloaded_bytes,
                                                    total_bytes,
                                                });
                                        }
                                    }
                                    _ => {}
                                }
                            });
                        });
                    });

                let is_maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                let top_inset = if is_maximized { 0.0 } else { 5.0 };
                let strip_rect = Rect::from_min_max(
                    Pos2::new(if is_maximized { 0.0 } else { 5.0 }, top_inset),
                    Pos2::new(
                        screen.width() - if is_maximized { 0.0 } else { 5.0 },
                        60.0,
                    ),
                );
                Self::handle_header_drag_and_double_click(
                    ctx,
                    ui,
                    strip_rect,
                    &occupied_rects,
                    "floating_header_drag_strip",
                );
            });

        (search_box_rect, genres_btn_rect, search_active)
    }

    fn render_genres_popover(&mut self, ctx: &egui::Context, anchor_rect: Option<Rect>) {
        if !self.genres_popover_open
            || self.active_details.is_some()
            || self.has_blocking_modal()
        {
            return;
        }
        let Some(anchor) = anchor_rect else {
            return;
        };
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.genres_popover_open = false;
            return;
        }

        let pop_w = 344.0;
        let screen_w = ctx.viewport_rect().width();
        let pos_x = (anchor.right() - pop_w).clamp(16.0, (screen_w - pop_w - 16.0).max(16.0));
        let pos_y = anchor.bottom() + 8.0;

        let mut picked_genre: Option<MediaGenre> = None;

        let area_resp = egui::Area::new(egui::Id::unique("genres_filter_popover"))
            .order(Order::Foreground)
            .fixed_pos(Pos2::new(pos_x, pos_y))
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(16, 20, 28, 232))
                    .stroke(Stroke::new(1.0, theme::FROST_GLASS_STROKE))
                    .shadow(egui::epaint::Shadow {
                        offset: [0, 6],
                        blur: 18,
                        spread: 0,
                        color: Color32::from_rgba_unmultiplied(0, 0, 0, 125),
                    })
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(Margin::same(14))
                    .show(ui, |ui| {
                        ui.set_width(pop_w - 28.0);
                        ui.label(
                            RichText::new("Filter by Genre")
                                .size(13.5)
                                .strong()
                                .color(theme::TEXT_PRIMARY),
                        );
                        ui.add_space(8.0);

                        for row in MediaGenre::ALL.chunks(3) {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                                let pill_w = ((pop_w - 28.0 - 12.0) / 3.0).max(80.0);
                                for &genre in row {
                                    let selected = self.selected_genre == genre;
                                    let btn = egui::Button::new(
                                        RichText::new(genre.label()).size(12.0).strong().color(
                                            if selected {
                                                theme::PRIMARY_TEXT
                                            } else {
                                                theme::TEXT_NAV_INACTIVE
                                            },
                                        ),
                                    )
                                    .fill(if selected {
                                        theme::PRIMARY
                                    } else {
                                        theme::KEYCAP_FILL
                                    })
                                    .stroke(Stroke::new(
                                        1.0,
                                        if selected {
                                            theme::BORDER_HOVER
                                        } else {
                                            theme::BORDER_CARD
                                        },
                                    ))
                                    .corner_radius(CornerRadius::same(14))
                                    .min_size(vec2(pill_w, 28.0));

                                    if ui
                                        .add(btn)
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        picked_genre = Some(genre);
                                    }
                                }
                            });
                            ui.add_space(4.0);
                        }
                    });
            });

        if let Some(genre) = picked_genre {
            self.selected_genre = genre;
            self.active_tab = ActiveTab::Discover;
            self.hero_index = 0;
            self.discover_page = 1;
            self.discover_items.clear();
            self.genres_popover_open = false;
            self.autocomplete_visible = false;
            self.start_discover_or_search(ctx, 1, false);
            return;
        }

        if ctx.input(|i| i.pointer.any_pressed())
            && let Some(pointer_pos) = ctx.input(|i| i.pointer.interact_pos())
        {
            let in_pop = area_resp.response.rect.contains(pointer_pos);
            let in_btn = anchor.contains(pointer_pos);
            if !in_pop && !in_btn {
                self.genres_popover_open = false;
            }
        }
    }

    fn submit_search_immediately(&mut self, ctx: &egui::Context) {
        self.debounce_deadline = None;
        self.autocomplete_visible = false;
        self.autocomplete_selected = None;
        self.active_tab = ActiveTab::Discover;
        self.close_active_details();
        self.active_search_query = self.search_input.trim().to_string();
        self.start_discover_or_search(ctx, 1, false);
    }

    fn render_autocomplete_popup(&mut self, ctx: &egui::Context, search_rect: Option<Rect>) {
        if !self.autocomplete_visible
            || self.autocomplete_items.is_empty()
            || self.active_tab != ActiveTab::Discover
            || self.search_input.trim().len() < 2
            || self.has_blocking_modal()
        {
            return;
        }

        let Some(anchor) = search_rect else {
            return;
        };

        let popup_pos = Pos2::new(anchor.left(), anchor.bottom() + 4.0);
        let popup_w = anchor.width().max(340.0);

        let mut clicked_item: Option<MediaItem> = None;

        let area_resp = egui::Area::new(egui::Id::unique("autocomplete_popup_area"))
            .order(Order::Foreground)
            .fixed_pos(popup_pos)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(16, 20, 28, 232))
                    .stroke(Stroke::new(1.0, theme::FROST_GLASS_STROKE))
                    .shadow(egui::epaint::Shadow {
                        offset: [0, 6],
                        blur: 18,
                        spread: 0,
                        color: Color32::from_rgba_unmultiplied(0, 0, 0, 125),
                    })
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::same(6))
                    .show(ui, |ui| {
                        ui.set_width(popup_w);
                        let items = self.autocomplete_items.clone();
                        for (idx, item) in items.iter().enumerate() {
                            let is_selected = self.autocomplete_selected == Some(idx);
                            let row_bg = if is_selected {
                                Color32::from_rgb(0x23, 0x2B, 0x3D)
                            } else {
                                Color32::TRANSPARENT
                            };

                            let row_resp = egui::Frame::new()
                                .fill(row_bg)
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Margin::symmetric(8, 6))
                                .show(ui, |ui| {
                                    ui.set_width(popup_w - 16.0);
                                    ui.horizontal(|ui| {
                                        let (bg, fg, tag) =
                                            theme::category_badge_colors(item.badge_category());
                                        theme::draw_badge(ui, tag, bg, fg);

                                        if let Some(status) =
                                            self.library_status_index.get_for_item(item)
                                        {
                                            let (s_bg, _s_border, s_fg) =
                                                theme::status_pill_colors(status);
                                            theme::draw_badge(ui, status.as_str(), s_bg, s_fg);
                                        }

                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&item.title)
                                                    .size(13.0)
                                                    .strong()
                                                    .color(theme::TEXT_PRIMARY),
                                            )
                                            .truncate(),
                                        );

                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                if !item.release_year.is_empty() {
                                                    ui.label(
                                                        RichText::new(&item.release_year)
                                                            .size(12.0)
                                                            .color(theme::TEXT_MUTED),
                                                    );
                                                }
                                                if let Some((source, rating)) = item.primary_rating()
                                                {
                                                    ui.label(
                                                        RichText::new(format!(
                                                            "★ {:.1} {}",
                                                            rating, source
                                                        ))
                                                        .size(11.5)
                                                        .strong()
                                                        .color(theme::GOLD_RATING),
                                                    );
                                                }
                                            },
                                        );
                                    });
                                })
                                .response
                                .interact(egui::Sense::click());

                            if row_resp.hovered() {
                                self.autocomplete_selected = Some(idx);
                            }
                            if row_resp.clicked() {
                                crate::ui::details_modal::record_details_origin_rect(
                                    ctx,
                                    row_resp.rect,
                                );
                                clicked_item = Some(item.clone());
                            }
                        }
                    });
            });

        if let Some(item) = clicked_item {
            self.autocomplete_visible = false;
            self.autocomplete_selected = None;
            self.open_details(ctx, item);
            return;
        }

        // Click-outside dismissal
        if ctx.input(|i| i.pointer.any_pressed()) {
            if let Some(pointer_pos) = ctx.input(|i| i.pointer.interact_pos()) {
                let inside_popup = area_resp.response.rect.contains(pointer_pos);
                let inside_search = anchor.contains(pointer_pos);
                if !inside_popup && !inside_search {
                    self.autocomplete_visible = false;
                    self.autocomplete_selected = None;
                }
            }
        }
    }

    fn render_floating_toast(&mut self, ctx: &egui::Context) {
        let Some(ref toast) = self.toast else {
            return;
        };
        let now = Instant::now();
        if now >= toast.expires_at {
            self.toast = None;
            return;
        }

        let elapsed = now.saturating_duration_since(toast.created_at).as_secs_f32();
        let remaining = toast.expires_at.saturating_duration_since(now).as_secs_f32();
        let fade_in = (elapsed / 0.16).clamp(0.0, 1.0);
        let fade_out = (remaining / 0.20).clamp(0.0, 1.0);
        let alpha = fade_in.min(fade_out);
        let glide_y = (1.0 - theme::ease_out_cubic(fade_in)) * 8.0;

        if elapsed < 0.16 || remaining < 0.20 {
            ctx.request_repaint();
        } else {
            let until_fade_out = toast
                .expires_at
                .saturating_duration_since(now)
                .saturating_sub(Duration::from_millis(200));
            ctx.request_repaint_after(until_fade_out.max(Duration::from_millis(16)));
        }

        let tone = classify_toast_tone(&toast.message, toast.is_error);
        let (border_col, badge_bg, icon_col) = match tone {
            ToastTone::Success => (
                Color32::from_rgba_unmultiplied(52, 211, 153, 95),
                Color32::from_rgba_unmultiplied(52, 211, 153, 34),
                Color32::from_rgb(0x34, 0xD3, 0x99),
            ),
            ToastTone::Error => (
                Color32::from_rgba_unmultiplied(248, 113, 113, 110),
                Color32::from_rgba_unmultiplied(248, 113, 113, 36),
                Color32::from_rgb(0xF8, 0x71, 0x71),
            ),
            ToastTone::Info => (
                Color32::from_rgba_unmultiplied(232, 176, 75, 95),
                Color32::from_rgba_unmultiplied(232, 176, 75, 34),
                Color32::from_rgb(0xE8, 0xB0, 0x4B),
            ),
        };

        let screen = ctx.viewport_rect();
        let max_text_w = (screen.width() * 0.42).clamp(240.0, 420.0);
        let msg = toast.message.clone();
        let mut dismissed = false;

        egui::Area::new(egui::Id::unique("floating_toast_pill"))
            .order(Order::Foreground)
            .anchor(egui::Align2::RIGHT_BOTTOM, vec2(-24.0, -24.0 + glide_y))
            .movable(false)
            .interactable(true)
            .show(ctx, |ui| {
                ui.multiply_opacity(alpha);

                let text_color = Color32::from_rgb(0xF1, 0xF5, 0xF9);
                let mut job = egui::text::LayoutJob::single_section(
                    msg,
                    egui::TextFormat {
                        font_id: egui::FontId::proportional(13.0),
                        color: text_color,
                        ..Default::default()
                    },
                );
                job.wrap = egui::text::TextWrapping {
                    max_width: max_text_w,
                    max_rows: 2,
                    break_anywhere: false,
                    overflow_character: Some('…'),
                };
                let galley = ui.painter().layout_job(job);

                let pad_x = 14.0_f32;
                let pad_y = 10.0_f32;
                let badge_size = 22.0_f32;
                let gap = 10.0_f32;
                let close_size = 18.0_f32;

                let text_w = galley.size().x;
                let text_h = galley.size().y;
                let toast_w = (pad_x + badge_size + gap + text_w + gap + close_size + pad_x)
                    .clamp(200.0, max_text_w + 88.0);
                let toast_h = text_h.max(badge_size) + pad_y * 2.0;

                let (toast_rect, _) =
                    ui.allocate_exact_size(vec2(toast_w, toast_h), Sense::hover());

                let rounding = CornerRadius::same(12);
                let shadow = egui::epaint::Shadow {
                    offset: [0, 8],
                    blur: 22,
                    spread: 0,
                    color: Color32::from_rgba_unmultiplied(0, 0, 0, 130),
                };
                ui.painter().add(shadow.as_shape(toast_rect, rounding));
                ui.painter().rect(
                    toast_rect,
                    rounding,
                    Color32::from_rgba_unmultiplied(16, 21, 30, 246),
                    Stroke::new(1.0, border_col),
                    egui::StrokeKind::Inside,
                );

                // Left 22x22 status circle badge
                let badge_center = Pos2::new(
                    toast_rect.left() + pad_x + badge_size * 0.5,
                    toast_rect.center().y,
                );
                ui.painter()
                    .circle_filled(badge_center, badge_size * 0.5, badge_bg);
                match tone {
                    ToastTone::Success => {
                        let st = Stroke::new(2.0, icon_col);
                        ui.painter().line_segment(
                            [badge_center + vec2(-4.2, 0.3), badge_center + vec2(-1.2, 3.3)],
                            st,
                        );
                        ui.painter().line_segment(
                            [badge_center + vec2(-1.2, 3.3), badge_center + vec2(4.6, -3.1)],
                            st,
                        );
                    }
                    ToastTone::Error => {
                        ui.painter().line_segment(
                            [badge_center + vec2(0.0, -4.6), badge_center + vec2(0.0, 1.3)],
                            Stroke::new(2.0, icon_col),
                        );
                        ui.painter()
                            .circle_filled(badge_center + vec2(0.0, 4.1), 1.25, icon_col);
                    }
                    ToastTone::Info => {
                        ui.painter()
                            .circle_filled(badge_center + vec2(0.0, -3.8), 1.25, icon_col);
                        ui.painter().line_segment(
                            [badge_center + vec2(0.0, -0.8), badge_center + vec2(0.0, 4.4)],
                            Stroke::new(2.0, icon_col),
                        );
                    }
                }

                // Message text
                let text_pos = Pos2::new(
                    toast_rect.left() + pad_x + badge_size + gap,
                    toast_rect.center().y - text_h * 0.5,
                );
                ui.painter().galley(text_pos, galley, text_color);

                // Right-aligned dismiss X button (18x18)
                let close_rect = Rect::from_center_size(
                    Pos2::new(
                        toast_rect.right() - pad_x - close_size * 0.5,
                        toast_rect.center().y,
                    ),
                    vec2(close_size, close_size),
                );
                let close_resp = ui
                    .interact(
                        close_rect,
                        egui::Id::unique("floating_toast_dismiss"),
                        Sense::click(),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand);
                let x_col = if close_resp.hovered() {
                    Color32::from_rgb(0xF8, 0xFA, 0xFC)
                } else {
                    Color32::from_rgb(0x94, 0xA3, 0xB8)
                };
                let cc = close_rect.center();
                ui.painter().line_segment(
                    [cc + vec2(-3.8, -3.8), cc + vec2(3.8, 3.8)],
                    Stroke::new(1.5, x_col),
                );
                ui.painter().line_segment(
                    [cc + vec2(3.8, -3.8), cc + vec2(-3.8, 3.8)],
                    Stroke::new(1.5, x_col),
                );
                if close_resp.clicked() {
                    dismissed = true;
                }
            });

        if dismissed {
            self.toast = None;
        }
    }
}

#[cfg(target_os = "windows")]
mod win32_frameless {
    use std::ffi::{c_char, c_void};
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
    use std::sync::OnceLock;
    use wry::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    const GWL_STYLE: i32 = -16;
    const GWLP_WNDPROC: i32 = -4;
    const WS_THICKFRAME: isize = 0x0004_0000;
    const WS_CAPTION: isize = 0x00C0_0000;
    const WS_MAXIMIZEBOX: isize = 0x0001_0000;
    const WS_MINIMIZEBOX: isize = 0x0002_0000;
    const WS_SYSMENU: isize = 0x0008_0000;
    const WM_SIZE: u32 = 0x0005;
    const WM_ACTIVATE: u32 = 0x0006;
    const WM_GETMINMAXINFO: u32 = 0x0024;
    const WM_WINDOWPOSCHANGING: u32 = 0x0046;
    const WM_STYLECHANGING: u32 = 0x007C;
    const WM_SETICON: u32 = 0x0080;
    const WM_NCCALCSIZE: u32 = 0x0083;
    const ICON_SMALL: usize = 0;
    const ICON_BIG: usize = 1;
    const SIZE_MAXIMIZED: usize = 2;
    const MONITOR_DEFAULTTONEAREST: u32 = 2;
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOZORDER: u32 = 0x0004;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SWP_FRAMECHANGED: u32 = 0x0020;
    const SWP_NOOWNERZORDER: u32 = 0x0200;
    const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
    const DWMWA_BORDER_COLOR: u32 = 34;
    const BG_WINDOW_COLORREF: u32 = 0x000F_0A08;

    static APP_HWND: AtomicIsize = AtomicIsize::new(0);
    static SUBCLASSED_HWND: AtomicIsize = AtomicIsize::new(0);
    static ORIG_WNDPROC: AtomicIsize = AtomicIsize::new(0);
    static ICON_APPLIED_HWND: AtomicIsize = AtomicIsize::new(0);
    static CACHED_HICONS: OnceLock<(isize, isize)> = OnceLock::new();
    static ALLOW_FULLSCREEN: AtomicBool = AtomicBool::new(false);

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub(super) struct POINT {
        pub(super) x: i32,
        pub(super) y: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub(super) struct RECT {
        pub(super) left: i32,
        pub(super) top: i32,
        pub(super) right: i32,
        pub(super) bottom: i32,
    }

    #[repr(C)]
    pub(super) struct MINMAXINFO {
        pub(super) pt_reserved: POINT,
        pub(super) pt_max_size: POINT,
        pub(super) pt_max_position: POINT,
        pub(super) pt_min_track_size: POINT,
        pub(super) pt_max_track_size: POINT,
    }

    #[repr(C)]
    pub(super) struct WindowPos {
        pub(super) hwnd: isize,
        pub(super) hwnd_insert_after: isize,
        pub(super) x: i32,
        pub(super) y: i32,
        pub(super) cx: i32,
        pub(super) cy: i32,
        pub(super) flags: u32,
    }

    #[repr(C)]
    struct StyleStruct {
        style_old: u32,
        style_new: u32,
    }

    #[repr(C)]
    struct MONITORINFO {
        cb_size: u32,
        rc_monitor: RECT,
        rc_work: RECT,
        dw_flags: u32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcessId() -> u32;
        fn LoadLibraryA(lp_lib_file_name: *const c_char) -> isize;
        fn GetProcAddress(h_module: isize, lp_proc_name: *const u8) -> *const c_void;
        fn FreeLibrary(h_lib_module: isize) -> i32;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnumWindows(
            lp_enum_func: unsafe extern "system" fn(isize, isize) -> i32,
            l_param: isize,
        ) -> i32;
        fn GetWindowThreadProcessId(hwnd: isize, lpdw_process_id: *mut u32) -> u32;
        fn IsWindow(hwnd: isize) -> i32;
        fn IsWindowVisible(hwnd: isize) -> i32;
        fn IsZoomed(hwnd: isize) -> i32;
        fn GetWindowRect(hwnd: isize, lp_rect: *mut RECT) -> i32;
        fn GetWindowLongPtrW(hwnd: isize, n_index: i32) -> isize;
        fn SetWindowLongPtrW(hwnd: isize, n_index: i32, dw_new_long: isize) -> isize;
        fn CallWindowProcW(
            lp_prev_wnd_func: isize,
            hwnd: isize,
            msg: u32,
            w_param: usize,
            l_param: isize,
        ) -> isize;
        fn DefWindowProcW(hwnd: isize, msg: u32, w_param: usize, l_param: isize) -> isize;
        fn MonitorFromWindow(hwnd: isize, dw_flags: u32) -> isize;
        fn GetMonitorInfoW(h_monitor: isize, lpmi: *mut MONITORINFO) -> i32;
        fn SetWindowPos(
            hwnd: isize,
            hwnd_insert_after: isize,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            u_flags: u32,
        ) -> i32;
        fn CreateIcon(
            h_instance: isize,
            n_width: i32,
            n_height: i32,
            c_planes: u8,
            c_bits_pixel: u8,
            lpb_and_bits: *const u8,
            lpb_xor_bits: *const u8,
        ) -> isize;
        fn SendMessageW(hwnd: isize, msg: u32, w_param: usize, l_param: isize) -> isize;
    }

    type DwmSetWindowAttributeFn = unsafe extern "system" fn(
        hwnd: isize,
        dw_attribute: u32,
        pv_attribute: *const c_void,
        cb_attribute: u32,
    ) -> i32;

    struct EnumState {
        pid: u32,
        hwnd: isize,
    }

    unsafe extern "system" fn enum_windows_cb(hwnd: isize, l_param: isize) -> i32 {
        let state = unsafe { &mut *(l_param as *mut EnumState) };
        let mut win_pid: u32 = 0;
        unsafe { GetWindowThreadProcessId(hwnd, &raw mut win_pid) };
        if win_pid == state.pid && unsafe { IsWindowVisible(hwnd) } != 0 {
            state.hwnd = hwnd;
            return 0;
        }
        1
    }

    fn find_app_hwnd() -> isize {
        let mut state = EnumState {
            pid: unsafe { GetCurrentProcessId() },
            hwnd: 0,
        };
        unsafe {
            EnumWindows(enum_windows_cb, (&raw mut state) as isize);
        }
        state.hwnd
    }

    fn resolve_app_hwnd() -> isize {
        let cached = APP_HWND.load(Ordering::Acquire);
        if cached != 0 && unsafe { IsWindow(cached) } != 0 {
            return cached;
        }
        let found = find_app_hwnd();
        if found != 0 {
            APP_HWND.store(found, Ordering::Release);
        }
        found
    }

    pub fn register_hwnd<T: HasWindowHandle>(provider: &T) {
        if let Ok(handle) = provider.window_handle()
            && let RawWindowHandle::Win32(win32) = handle.as_raw()
        {
            APP_HWND.store(win32.hwnd.get(), Ordering::Release);
        }
    }

    pub fn register_hwnd_and_install<T: HasWindowHandle>(provider: &T) {
        register_hwnd(provider);
        strip_top_caption_line();
    }

    pub fn set_allow_fullscreen(allow: bool) {
        ALLOW_FULLSCREEN.store(allow, Ordering::Release);
    }

    fn query_monitor_info(hwnd: isize) -> Option<MONITORINFO> {
        let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        if hmon == 0 {
            return None;
        }
        let mut mi = MONITORINFO {
            cb_size: std::mem::size_of::<MONITORINFO>() as u32,
            rc_monitor: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            rc_work: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            dw_flags: 0,
        };
        if unsafe { GetMonitorInfoW(hmon, &raw mut mi) } != 0 {
            Some(mi)
        } else {
            None
        }
    }

    pub(super) fn apply_frameless_window_style(style: isize) -> isize {
        (style & !WS_CAPTION) | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_SYSMENU
    }

    pub(super) fn apply_work_area_minmax(
        mmi: &mut MINMAXINFO,
        rc_monitor: RECT,
        rc_work: RECT,
    ) {
        let work_w = rc_work.right - rc_work.left;
        let work_h = rc_work.bottom - rc_work.top;
        mmi.pt_max_position.x = rc_work.left - rc_monitor.left;
        mmi.pt_max_position.y = rc_work.top - rc_monitor.top;
        mmi.pt_max_size.x = work_w;
        mmi.pt_max_size.y = work_h;
        mmi.pt_max_track_size = mmi.pt_max_size;
    }

    pub(super) fn apply_work_area_window_pos(wp: &mut WindowPos, rc_work: RECT) {
        if (wp.flags & SWP_NOSIZE) == 0 {
            wp.x = rc_work.left;
            wp.y = rc_work.top;
            wp.cx = rc_work.right - rc_work.left;
            wp.cy = rc_work.bottom - rc_work.top;
        }
    }

    pub(super) fn rect_extends_beyond_work_area(rect: RECT, rc_work: RECT) -> bool {
        rect.left < rc_work.left
            || rect.top < rc_work.top
            || rect.right > rc_work.right
            || rect.bottom > rc_work.bottom
    }

    fn clamp_hwnd_to_work_area_if_needed(hwnd: isize) {
        let Some(mi) = query_monitor_info(hwnd) else {
            return;
        };
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if unsafe { GetWindowRect(hwnd, &raw mut rect) } == 0 {
            return;
        }
        if rect_extends_beyond_work_area(rect, mi.rc_work) {
            let work_w = mi.rc_work.right - mi.rc_work.left;
            let work_h = mi.rc_work.bottom - mi.rc_work.top;
            unsafe {
                SetWindowPos(
                    hwnd,
                    0,
                    mi.rc_work.left,
                    mi.rc_work.top,
                    work_w,
                    work_h,
                    SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
        }
    }

    unsafe fn call_orig_wnd_proc(
        hwnd: isize,
        msg: u32,
        w_param: usize,
        l_param: isize,
    ) -> isize {
        let orig = ORIG_WNDPROC.load(Ordering::Acquire);
        if orig != 0 {
            unsafe { CallWindowProcW(orig, hwnd, msg, w_param, l_param) }
        } else {
            unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) }
        }
    }

    unsafe extern "system" fn frameless_wnd_proc(
        hwnd: isize,
        msg: u32,
        w_param: usize,
        l_param: isize,
    ) -> isize {
        if msg == WM_NCCALCSIZE && w_param != 0 {
            return 0;
        }

        if msg == WM_STYLECHANGING
            && l_param != 0
            && (w_param as i32) == GWL_STYLE
            && !ALLOW_FULLSCREEN.load(Ordering::Acquire)
        {
            let ss = unsafe { &mut *(l_param as *mut StyleStruct) };
            ss.style_new = apply_frameless_window_style(ss.style_new as isize) as u32;
        }

        if msg == WM_GETMINMAXINFO && l_param != 0 {
            unsafe { call_orig_wnd_proc(hwnd, msg, w_param, l_param) };
            if !ALLOW_FULLSCREEN.load(Ordering::Acquire)
                && let Some(mi) = query_monitor_info(hwnd)
            {
                let mmi = unsafe { &mut *(l_param as *mut MINMAXINFO) };
                apply_work_area_minmax(mmi, mi.rc_monitor, mi.rc_work);
            }
            return 0;
        }

        if msg == WM_WINDOWPOSCHANGING
            && l_param != 0
            && !ALLOW_FULLSCREEN.load(Ordering::Acquire)
            && unsafe { IsZoomed(hwnd) } != 0
        {
            let wp = unsafe { &mut *(l_param as *mut WindowPos) };
            if (wp.flags & SWP_NOSIZE) == 0
                && let Some(mi) = query_monitor_info(hwnd)
            {
                apply_work_area_window_pos(wp, mi.rc_work);
            }
        }

        let res = unsafe { call_orig_wnd_proc(hwnd, msg, w_param, l_param) };

        if ((msg == WM_SIZE && w_param == SIZE_MAXIMIZED)
            || (msg == WM_ACTIVATE && (w_param & 0xFFFF) != 0))
            && !ALLOW_FULLSCREEN.load(Ordering::Acquire)
            && unsafe { IsZoomed(hwnd) } != 0
        {
            clamp_hwnd_to_work_area_if_needed(hwnd);
        }

        res
    }

    pub fn strip_top_caption_line() {
        let hwnd = resolve_app_hwnd();
        if hwnd == 0 {
            return;
        }

        // Install idempotent WNDPROC subclass first so WM_STYLECHANGING and WM_NCCALCSIZE are active
        let cur_proc = unsafe { GetWindowLongPtrW(hwnd, GWLP_WNDPROC) };
        let our_proc = frameless_wnd_proc as *const () as isize;
        if cur_proc != our_proc
            && SUBCLASSED_HWND
                .compare_exchange(0, hwnd, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        {
            let prev = unsafe { SetWindowLongPtrW(hwnd, GWLP_WNDPROC, our_proc) };
            ORIG_WNDPROC.store(prev, Ordering::Release);
        }

        let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) };
        if style != 0 {
            let desired_style = apply_frameless_window_style(style);
            if desired_style != style {
                unsafe {
                    SetWindowLongPtrW(hwnd, GWL_STYLE, desired_style);
                    SetWindowPos(
                        hwnd,
                        0,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOMOVE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
                    );
                }
            }
        }

        apply_window_taskbar_icons(hwnd);

        let dwmapi = unsafe { LoadLibraryA(c"dwmapi.dll".as_ptr()) };
        if dwmapi == 0 {
            return;
        }

        let proc_ptr = unsafe { GetProcAddress(dwmapi, c"DwmSetWindowAttribute".as_ptr().cast()) };
        if !proc_ptr.is_null() {
            let dwm_set_window_attribute: DwmSetWindowAttributeFn =
                unsafe { std::mem::transmute(proc_ptr) };

            let dark_mode: i32 = 1;
            unsafe {
                dwm_set_window_attribute(
                    hwnd,
                    DWMWA_USE_IMMERSIVE_DARK_MODE,
                    (&raw const dark_mode).cast(),
                    std::mem::size_of::<i32>() as u32,
                );
            }

            let border_color: u32 = BG_WINDOW_COLORREF;
            unsafe {
                dwm_set_window_attribute(
                    hwnd,
                    DWMWA_BORDER_COLOR,
                    (&raw const border_color).cast(),
                    std::mem::size_of::<u32>() as u32,
                );
            }
        }

        unsafe {
            FreeLibrary(dwmapi);
        }
    }

    fn create_hicon_from_rgba(rgba: &[u8], w: u32, h: u32) -> isize {
        let pixel_count = (w * h) as usize;
        if rgba.len() != pixel_count * 4 {
            return 0;
        }
        let mut bgra = Vec::with_capacity(rgba.len());
        let mut and_mask = Vec::with_capacity(pixel_count);
        for px in rgba.chunks_exact(4) {
            bgra.push(px[2]);
            bgra.push(px[1]);
            bgra.push(px[0]);
            bgra.push(px[3]);
            and_mask.push(px[3].wrapping_sub(u8::MAX));
        }
        unsafe {
            CreateIcon(
                0,
                w as i32,
                h as i32,
                1,
                32,
                and_mask.as_ptr(),
                bgra.as_ptr(),
            )
        }
    }

    pub(super) fn get_or_create_app_hicons() -> (isize, isize) {
        *CACHED_HICONS.get_or_init(|| {
            let bytes = include_bytes!("../../assets/cinevault_logo.png");
            let Ok(img) = image::load_from_memory(bytes) else {
                return (0, 0);
            };
            let rgba = img.into_rgba8();
            let big_img = image::imageops::resize(&rgba, 32, 32, image::imageops::FilterType::Lanczos3);
            let small_img = image::imageops::resize(&rgba, 16, 16, image::imageops::FilterType::Lanczos3);
            let hicon_big = create_hicon_from_rgba(big_img.as_raw(), 32, 32);
            let hicon_small = create_hicon_from_rgba(small_img.as_raw(), 16, 16);
            (hicon_big, hicon_small)
        })
    }

    fn apply_window_taskbar_icons(hwnd: isize) {
        if ICON_APPLIED_HWND.swap(hwnd, Ordering::AcqRel) == hwnd {
            return;
        }
        let (hicon_big, hicon_small) = get_or_create_app_hicons();
        unsafe {
            if hicon_big != 0 {
                SendMessageW(hwnd, WM_SETICON, ICON_BIG, hicon_big);
            }
            if hicon_small != 0 {
                SendMessageW(hwnd, WM_SETICON, ICON_SMALL, hicon_small);
            }
        }
    }

    pub fn sync_maximized_work_area() {
        strip_top_caption_line();
        if ALLOW_FULLSCREEN.load(Ordering::Acquire) {
            return;
        }
        let hwnd = resolve_app_hwnd();
        if hwnd == 0 || unsafe { IsZoomed(hwnd) } == 0 {
            return;
        }
        if let Some(mi) = query_monitor_info(hwnd) {
            let work_w = mi.rc_work.right - mi.rc_work.left;
            let work_h = mi.rc_work.bottom - mi.rc_work.top;
            unsafe {
                SetWindowPos(
                    hwnd,
                    0,
                    mi.rc_work.left,
                    mi.rc_work.top,
                    work_w,
                    work_h,
                    SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod win32_frameless {
    pub fn register_hwnd<T>(_provider: &T) {}
    pub fn register_hwnd_and_install<T>(_provider: &T) {}
    pub fn set_allow_fullscreen(_allow: bool) {}
    pub fn strip_top_caption_line() {}
    pub fn sync_maximized_work_area() {}
}

impl CineVaultApp {
    fn render_current_tab_view(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        match self.active_tab {
            ActiveTab::Discover => {
                self.maybe_enrich_spotlight_hero(ctx);
                self.maybe_refresh_recommendations(ctx);
                let act = render_discover_view(
                    ui,
                    DiscoverViewState {
                        category: self.category,
                        selected_genre: self.selected_genre,
                        active_query: &self.active_search_query,
                        items: &self.discover_items,
                        watching_entries: &self.continue_watching_entries,
                        recommendation_shelves: &self.recommendation_shelves,
                        hero_index: &mut self.hero_index,
                        hovered_card_id: &mut self.hovered_card_id,
                        page: self.discover_page,
                        total_pages: self.discover_total_pages,
                        is_loading: self.discover_loading,
                        is_loading_more: self.discover_loading_more,
                        error_message: self.discover_error.as_deref(),
                        library_statuses: &self.library_status_index,
                        resolved_hero_backdrops: &self.resolved_hero_backdrops,
                    },
                    &mut self.image_cache,
                    &self.runtime,
                    &self.tx,
                );

                if let Some(act) = act {
                    match act {
                        DiscoverUiAction::Refresh => {
                            self.hero_index = 0;
                            self.start_discover_or_search(ctx, 1, false);
                        }
                        DiscoverUiAction::ClearGenre => {
                            self.selected_genre = MediaGenre::All;
                            self.hero_index = 0;
                            self.discover_page = 1;
                            self.discover_items.clear();
                            self.start_discover_or_search(ctx, 1, false);
                        }
                        DiscoverUiAction::BrowseGenre(genre) => {
                            self.selected_genre = genre;
                            self.hero_index = 0;
                            self.discover_page = 1;
                            self.discover_items.clear();
                            self.autocomplete_visible = false;
                            self.start_discover_or_search(ctx, 1, false);
                        }
                        DiscoverUiAction::BrowseCategory(category) => {
                            self.selected_genre = MediaGenre::All;
                            self.select_discover_category(ctx, category);
                        }
                        DiscoverUiAction::LoadMore => {
                            if !self.discover_loading_more
                                && self.discover_page < self.discover_total_pages
                            {
                                let next_page = self.discover_page + 1;
                                self.start_discover_or_search(ctx, next_page, true);
                            }
                        }
                        DiscoverUiAction::OpenSettings => {
                            self.open_settings_modal();
                        }
                        DiscoverUiAction::SwitchToLibrary => {
                            let old_idx = self.current_nav_page_index();
                            if old_idx != 1 {
                                let outgoing = self.capture_outgoing_page_snapshot();
                                self.active_tab = ActiveTab::Library;
                                self.begin_page_slide(old_idx, outgoing);
                            } else {
                                self.active_tab = ActiveTab::Library;
                            }
                        }
                        DiscoverUiAction::OpenDetails(item) => {
                            self.open_details(ctx, item);
                        }
                        DiscoverUiAction::SetStatus(item, status) => {
                            self.handle_set_discover_status(ctx, &item, status);
                        }
                        DiscoverUiAction::SetWatchPriority(item, priority) => {
                            if let Some(ref db) = self.db {
                                match db.update_watch_priority_by_identity(
                                    &item.imdb_id,
                                    item.tmdb_id,
                                    &item.media_type,
                                    priority,
                                ) {
                                    Ok(Some(saved)) => {
                                        self.refresh_library();
                                        self.schedule_google_drive_sync(ctx);
                                        self.set_toast(
                                            format!(
                                                "Marked '{}' as {}",
                                                saved.title,
                                                priority.label()
                                            ),
                                            false,
                                        );
                                    }
                                    Ok(None) => {}
                                    Err(e) => self.set_toast(e, true),
                                }
                            }
                        }
                        DiscoverUiAction::RemoveFromLibrary(item) => {
                            self.handle_remove_discover_item(ctx, &item);
                        }
                        DiscoverUiAction::IncrementEpisode {
                            imdb_id,
                            tmdb_id,
                            media_type,
                        } => {
                            self.handle_increment_episode(ctx, &imdb_id, tmdb_id, &media_type);
                        }
                    }
                }
            }
            ActiveTab::Library => {
                let act = egui::Frame::new()
                    .fill(Color32::TRANSPARENT)
                    .inner_margin(Margin {
                        left: 24,
                        right: 24,
                        top: 76,
                        bottom: 16,
                    })
                    .show(ui, |ui| {
                        render_library_view(
                            ui,
                            LibraryViewState {
                                entries: &self.library_entries,
                                status_filter: self.library_status_filter,
                                total_count: self.library_total_count,
                                status_counts: &self.library_status_counts,
                                search_query: &self.library_search_query,
                                sort: self.library_sort,
                            },
                            &mut self.image_cache,
                            &self.runtime,
                            &self.tx,
                        )
                    })
                    .inner;

                if let Some(act) = act {
                    match act {
                        LibraryUiAction::SelectStatusFilter(filter) => {
                            self.library_status_filter = filter;
                            if filter == Some(WatchStatus::WatchLater) {
                                self.library_sort = LibrarySort::Priority;
                            }
                            self.refresh_library();
                        }
                        LibraryUiAction::SearchChanged(q) => {
                            self.library_search_query = q;
                            self.refresh_library();
                        }
                        LibraryUiAction::SortChanged(sort) => {
                            self.library_sort = sort;
                            self.refresh_library();
                        }
                        LibraryUiAction::OpenDetails(entry) => {
                            self.open_details(ctx, entry.to_media_item());
                        }
                        LibraryUiAction::SetStatus {
                            imdb_id,
                            tmdb_id,
                            media_type,
                            status,
                        } => {
                            if let Some(ref db) = self.db {
                                match db.update_status_by_identity(
                                    &imdb_id,
                                    tmdb_id,
                                    &media_type,
                                    status,
                                ) {
                                    Ok(Some(saved)) => {
                                        self.refresh_library();
                                        self.schedule_google_drive_sync(ctx);
                                        let msg = if status == WatchStatus::Watching
                                            && saved.status == WatchStatus::WatchLater
                                        {
                                            format!(
                                                "Watching limit ({}) reached — moved '{}' to Watch Later",
                                                crate::models::MAX_WATCHING_ITEMS,
                                                saved.title
                                            )
                                        } else {
                                            format!("Updated status to {}.", saved.status.as_str())
                                        };
                                        self.set_toast(msg, false);
                                    }
                                    Ok(None) => {}
                                    Err(e) => self.set_toast(e, true),
                                }
                            }
                        }
                        LibraryUiAction::SetWatchPriority {
                            imdb_id,
                            tmdb_id,
                            media_type,
                            priority,
                        } => {
                            if let Some(ref db) = self.db {
                                match db.update_watch_priority_by_identity(
                                    &imdb_id,
                                    tmdb_id,
                                    &media_type,
                                    priority,
                                ) {
                                    Ok(Some(saved)) => {
                                        self.refresh_library();
                                        self.schedule_google_drive_sync(ctx);
                                        self.set_toast(
                                            format!(
                                                "Marked '{}' as {}",
                                                saved.title,
                                                priority.label()
                                            ),
                                            false,
                                        );
                                    }
                                    Ok(None) => {}
                                    Err(e) => self.set_toast(e, true),
                                }
                            }
                        }
                        LibraryUiAction::IncrementEpisode {
                            imdb_id,
                            tmdb_id,
                            media_type,
                        } => {
                            self.handle_increment_episode(ctx, &imdb_id, tmdb_id, &media_type);
                        }
                        LibraryUiAction::RemoveEntry {
                            imdb_id,
                            tmdb_id,
                            media_type,
                        } => {
                            if let Some(ref db) = self.db {
                                match db.remove_entry_by_identity(&imdb_id, tmdb_id, &media_type) {
                                    Ok(_) => {
                                        self.refresh_library();
                                        self.schedule_google_drive_sync(ctx);
                                        self.set_toast("Removed title from library.", false);
                                    }
                                    Err(e) => self.set_toast(e, true),
                                }
                            }
                        }
                        LibraryUiAction::SwitchToDiscover => {
                            let old_idx = self.current_nav_page_index();
                            let outgoing = self.capture_outgoing_page_snapshot();
                            self.active_tab = ActiveTab::Discover;
                            self.begin_page_slide(old_idx, outgoing);
                            self.maybe_auto_top_up_discover(ctx);
                        }
                        LibraryUiAction::ClearFilters => {
                            self.library_status_filter = None;
                            self.library_search_query.clear();
                            self.refresh_library();
                        }
                    }
                }
            }
        }
    }

    fn render_outgoing_snapshot(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        outgoing: &OutgoingPageSnapshot,
    ) {
        match outgoing {
            OutgoingPageSnapshot::Discover {
                category,
                selected_genre,
                active_query,
                items,
                watching_entries,
                recommendation_shelves,
                hero_index,
            } => {
                let flag_id = egui::Id::unique("page_slide_outgoing_active");
                ctx.data_mut(|d| d.insert_temp(flag_id, true));
                let mut out_hero_idx = *hero_index;
                let mut out_hovered: Option<String> = None;
                let _ = render_discover_view(
                    ui,
                    DiscoverViewState {
                        category: *category,
                        selected_genre: *selected_genre,
                        active_query,
                        items,
                        watching_entries,
                        recommendation_shelves,
                        hero_index: &mut out_hero_idx,
                        hovered_card_id: &mut out_hovered,
                        page: 1,
                        total_pages: 1,
                        is_loading: false,
                        is_loading_more: false,
                        error_message: None,
                        library_statuses: &self.library_status_index,
                        resolved_hero_backdrops: &self.resolved_hero_backdrops,
                    },
                    &mut self.image_cache,
                    &self.runtime,
                    &self.tx,
                );
                ctx.data_mut(|d| d.remove::<bool>(flag_id));
            }
            OutgoingPageSnapshot::Library {
                entries,
                total_count,
                status_counts,
                status_filter,
                search_query,
                sort,
            } => {
                let _ = egui::Frame::new()
                    .fill(Color32::TRANSPARENT)
                    .inner_margin(Margin {
                        left: 24,
                        right: 24,
                        top: 76,
                        bottom: 16,
                    })
                    .show(ui, |ui| {
                        render_library_view(
                            ui,
                            LibraryViewState {
                                entries,
                                status_filter: *status_filter,
                                total_count: *total_count,
                                status_counts,
                                search_query,
                                sort: *sort,
                            },
                            &mut self.image_cache,
                            &self.runtime,
                            &self.tx,
                        )
                    });
            }
        }
    }

    fn render_main_workspace(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let panel_rect = ui.max_rect();
        let width = panel_rect.width().max(1.0);
        if let Some(tr) = self.page_slide_transition.take() {
            let raw_t = (Instant::now()
                .saturating_duration_since(tr.started_at)
                .as_secs_f32()
                / 0.26)
                .clamp(0.0, 1.0);
            if raw_t < 1.0 {
                let eased = theme::ease_out_cubic(raw_t);
                ui.set_clip_rect(panel_rect);

                // 1. Outgoing page sliding out opposite capsule travel
                let out_offset_x = -tr.direction * eased * width;
                let out_rect = panel_rect.translate(vec2(out_offset_x, 0.0));
                let mut out_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .scope_id(egui::Id::unique("page_slide_outgoing"))
                        .max_rect(out_rect)
                        .sense(Sense::hover()),
                );
                out_ui.set_clip_rect(panel_rect);
                out_ui.multiply_opacity(1.0 - eased * 0.65);
                self.render_outgoing_snapshot(ctx, &mut out_ui, &tr.outgoing);

                // 2. Incoming page sliding in from destination side
                let in_offset_x = tr.direction * (1.0 - eased) * width;
                let in_rect = panel_rect.translate(vec2(in_offset_x, 0.0));
                let mut in_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .scope_id(egui::Id::unique("page_slide_incoming"))
                        .max_rect(in_rect),
                );
                in_ui.set_clip_rect(panel_rect);
                in_ui.multiply_opacity(0.35 + eased * 0.65);
                self.render_current_tab_view(ctx, &mut in_ui);

                if self.page_slide_transition.is_none() {
                    self.page_slide_transition = Some(tr);
                }
                ctx.request_repaint();
            } else {
                self.render_current_tab_view(ctx, ui);
            }
        } else {
            self.render_current_tab_view(ctx, ui);
        }
    }
}

impl eframe::App for CineVaultApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        let active_boot_frame = if let Some(started_at) = self.boot_started_at {
            let skipped = ctx.input_mut(|i| {
                i.consume_key(Modifiers::NONE, Key::Escape)
                    || i.consume_key(Modifiers::NONE, Key::Space)
                    || i.consume_key(Modifiers::NONE, Key::Enter)
            });
            if skipped {
                self.boot_started_at = None;
                None
            } else {
                let boot_frame = eval_boot_frame(started_at.elapsed(), &self.boot_config);
                if boot_frame.progress >= 1.0 {
                    self.boot_started_at = None;
                    None
                } else {
                    ctx.request_repaint();
                    Some(boot_frame)
                }
            }
        } else {
            None
        };

        let is_minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));

        if self.post_maximize_strip_pending {
            self.post_maximize_strip_pending = false;
            win32_frameless::sync_maximized_work_area();
        }

        if self.was_minimized && !is_minimized {
            win32_frameless::sync_maximized_work_area();
            self.post_maximize_strip_pending = true;
            ctx.request_repaint();
        }
        self.was_minimized = is_minimized;

        if !self.initial_load_started {
            self.initial_load_started = true;
            win32_frameless::register_hwnd_and_install(frame);
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
            self.post_maximize_strip_pending = true;
            self.start_imdb_ratings_sync_if_needed(&ctx);
            self.start_discover_or_search(&ctx, 1, false);
            if self.needs_whats_new_tag_fetch {
                self.needs_whats_new_tag_fetch = false;
                self.start_whats_new_tag_fetch(&ctx);
            }
            self.start_update_check(&ctx, true);
            if self.drive_connected && self.config.google_drive_auto_sync {
                self.start_google_drive_sync(&ctx, false);
            }
        }

        self.drain_events(&ctx);
        self.process_debounce(&ctx);
        self.process_drive_sync_debounce(&ctx);

        let is_trailer_fullscreen = self
            .active_details
            .as_ref()
            .is_some_and(|d| d.trailer_fullscreen);
        win32_frameless::set_allow_fullscreen(is_trailer_fullscreen);

        let search_id = egui::Id::unique("global_search_input");
        if !self.has_blocking_modal()
            && ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::K))
        {
            let old_idx = self.current_nav_page_index();
            let outgoing = (self.active_tab != ActiveTab::Discover)
                .then(|| self.capture_outgoing_page_snapshot());
            self.active_tab = ActiveTab::Discover;
            if let Some(snap) = outgoing {
                self.begin_page_slide(old_idx, snap);
            }
            self.genres_popover_open = false;
            self.close_active_details();
            ctx.memory_mut(|m| m.request_focus(search_id));
        }

        if !is_trailer_fullscreen {
            self.render_floating_toast(&ctx);
        }

        self.handle_borderless_window_chrome(&ctx, is_trailer_fullscreen);

        // Integrated 48.0px merged title bar when inline Details View is open
        if self.active_details.is_some() && !is_trailer_fullscreen {
            let screen = ctx.viewport_rect();
            let pad_x = if screen.width() < 1180.0 { 16 } else { 26 };
            let bar_resp = egui::Panel::top("details_merged_title_bar")
                .exact_size(48.0)
                .show_separator_line(false)
                .frame(
                    egui::Frame::new()
                        .fill(theme::BG_WINDOW)
                        .stroke(Stroke::NONE)
                        .inner_margin(Margin::symmetric(pad_x, 8)),
                )
                .show(ui, |ui| {
                    let mut occupied_rects: Vec<Rect> = Vec::with_capacity(2);
                    ui.horizontal(|ui| {
                        ui.set_height(32.0);
                        let brand_resp = self.render_brand_wordmark(&ctx, ui);
                        occupied_rects.push(brand_resp.rect);

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let win_ctrl_rect = self.render_window_controls(&ctx, ui);
                            occupied_rects.push(win_ctrl_rect);
                        });
                    });

                    let is_maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                    let strip_rect = Rect::from_min_max(
                        Pos2::new(if is_maximized { 0.0 } else { 5.0 }, if is_maximized { 0.0 } else { 5.0 }),
                        Pos2::new(screen.width() - if is_maximized { 0.0 } else { 5.0 }, 48.0),
                    );
                    Self::handle_header_drag_and_double_click(
                        &ctx,
                        ui,
                        strip_rect,
                        &occupied_rects,
                        "details_title_bar_drag_strip",
                    );
                });
            let bar_rect = bar_resp.response.rect;
            ui.painter().line_segment(
                [
                    Pos2::new(bar_rect.left(), bar_rect.bottom()),
                    Pos2::new(bar_rect.right(), bar_rect.bottom()),
                ],
                Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 18)),
            );
        }

        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(if is_trailer_fullscreen {
                        Color32::BLACK
                    } else {
                        theme::BG_WINDOW
                    })
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::ZERO)
                    .inner_margin(Margin::ZERO),
            )
            .show(ui, |ui| {
                if let Some(mut details_state) = self.active_details.take() {
                    let now = Instant::now();
                    let entry_progress = details_state.transition_progress(now);
                    let entry_complete = details_state.is_transition_complete(now);
                    if !entry_complete {
                        let bg_rect = ui.max_rect();
                        let mut bg_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .scope_id(egui::Id::unique("details_entry_bg"))
                                .max_rect(bg_rect)
                                .sense(Sense::hover()),
                        );
                        bg_ui.set_clip_rect(bg_rect);
                        self.render_main_workspace(&ctx, &mut bg_ui);
                        let scrim_alpha = (entry_progress * 246.0).round() as u8;
                        if scrim_alpha > 0 {
                            let scrim = Color32::from_rgba_unmultiplied(
                                theme::BG_WINDOW.r(),
                                theme::BG_WINDOW.g(),
                                theme::BG_WINDOW.b(),
                                scrim_alpha,
                            );
                            ui.painter().rect_filled(bg_rect, 0.0, scrim);
                        }
                    } else if !is_trailer_fullscreen {
                        ui.painter()
                            .rect_filled(ui.max_rect(), CornerRadius::ZERO, theme::BG_WINDOW);
                    }

                    let source_tab_label = match self.active_tab {
                        ActiveTab::Discover => "Discover",
                        ActiveTab::Library => "My Library",
                    };
                    let allow_escape = !self.has_blocking_modal()
                        && !self.autocomplete_visible
                        && !self.genres_popover_open;
                    let allow_webview =
                        !self.has_blocking_modal() && !details_state.is_trailer_suppressed();
                    let webview_frame = if !allow_webview {
                        if details_state.is_trailer_suppressed() {
                            details_state.banner_video_enabled = false;
                        }
                        details_state.close_trailer();
                        None
                    } else {
                        Some(&*frame)
                    };
                    let details_action = if !entry_complete {
                        let mut fg_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .scope_id(egui::Id::unique("details_entry_fg"))
                                .max_rect(ui.max_rect()),
                        );
                        render_details_view(
                            &mut fg_ui,
                            webview_frame,
                            &mut details_state,
                            source_tab_label,
                            &self.config.region,
                            allow_escape,
                            &mut self.image_cache,
                            &self.runtime,
                            &self.tx,
                        )
                    } else {
                        render_details_view(
                            ui,
                            webview_frame,
                            &mut details_state,
                            source_tab_label,
                            &self.config.region,
                            allow_escape,
                            &mut self.image_cache,
                            &self.runtime,
                            &self.tx,
                        )
                    };

                    let mut keep_open = true;
                    if let Some(act) = details_action {
                        match act {
                            DetailsViewAction::Close => {
                                keep_open = false;
                            }
                            DetailsViewAction::SaveEntry(entry) => {
                                if let Some(ref db) = self.db {
                                    match db.upsert_entry(&entry) {
                                        Ok(saved) => {
                                            details_state.in_library = true;
                                            details_state.status = saved.status;
                                            details_state.watch_priority =
                                                crate::models::WatchPriority::from_i32(
                                                    saved.watch_priority,
                                                );
                                            details_state.paused_at_seconds =
                                                saved.paused_at_seconds;
                                            details_state.timestamp_input =
                                                format_timestamp(saved.paused_at_seconds);
                                            details_state.date_added = saved.date_added;
                                            self.refresh_library();
                                            self.maybe_auto_top_up_discover(&ctx);
                                            self.schedule_google_drive_sync(&ctx);
                                            let msg = if entry.status == WatchStatus::Watching
                                                && saved.status == WatchStatus::WatchLater
                                            {
                                                format!(
                                                    "Watching limit ({}) reached — saved '{}' to Watch Later",
                                                    crate::models::MAX_WATCHING_ITEMS,
                                                    saved.title
                                                )
                                            } else {
                                                format!("Saved '{}' to My Library.", saved.title)
                                            };
                                            self.set_toast(msg, false);
                                        }
                                        Err(e) => self.set_toast(e, true),
                                    }
                                }
                            }
                            DetailsViewAction::SavePausedTimestamp(entry) => {
                                if let Some(ref db) = self.db {
                                    match db.upsert_entry(&entry) {
                                        Ok(saved) => {
                                            details_state.in_library = true;
                                            details_state.status = saved.status;
                                            details_state.watch_priority =
                                                crate::models::WatchPriority::from_i32(
                                                    saved.watch_priority,
                                                );
                                            details_state.paused_at_seconds =
                                                saved.paused_at_seconds;
                                            details_state.timestamp_input =
                                                format_timestamp(saved.paused_at_seconds);
                                            details_state.date_added = saved.date_added;
                                            self.refresh_library();
                                            self.maybe_auto_top_up_discover(&ctx);
                                            self.schedule_google_drive_sync(&ctx);
                                            let msg = if entry.status == WatchStatus::Watching
                                                && saved.status == WatchStatus::WatchLater
                                            {
                                                format!(
                                                    "Watching limit ({}) reached — saved '{}' to Watch Later",
                                                    crate::models::MAX_WATCHING_ITEMS,
                                                    saved.title
                                                )
                                            } else {
                                                format!(
                                                    "Saved pause timestamp: {}",
                                                    format_timestamp(saved.paused_at_seconds)
                                                )
                                            };
                                            self.set_toast(msg, false);
                                        }
                                        Err(e) => self.set_toast(e, true),
                                    }
                                }
                            }
                            DetailsViewAction::SetWatchPriority(priority) => {
                                if let Some(ref db) = self.db {
                                    match db.update_watch_priority_by_identity(
                                        &details_state.item.imdb_id,
                                        details_state.item.tmdb_id,
                                        &details_state.item.media_type,
                                        priority,
                                    ) {
                                        Ok(Some(saved)) => {
                                            details_state.watch_priority =
                                                crate::models::WatchPriority::from_i32(
                                                    saved.watch_priority,
                                                );
                                            self.refresh_library();
                                            self.schedule_google_drive_sync(&ctx);
                                            self.set_toast(
                                                format!(
                                                    "Marked '{}' as {}",
                                                    saved.title,
                                                    priority.label()
                                                ),
                                                false,
                                            );
                                        }
                                        Ok(None) => {}
                                        Err(e) => self.set_toast(e, true),
                                    }
                                }
                            }
                            DetailsViewAction::RemoveEntry {
                                imdb_id,
                                tmdb_id,
                                media_type,
                            } => {
                                if let Some(ref db) = self.db {
                                    match db.remove_entry_by_identity(&imdb_id, tmdb_id, &media_type) {
                                        Ok(_) => {
                                            self.refresh_library();
                                            self.maybe_auto_top_up_discover(&ctx);
                                            self.schedule_google_drive_sync(&ctx);
                                            self.set_toast("Removed title from My Library.", false);
                                            keep_open = false;
                                        }
                                        Err(e) => self.set_toast(e, true),
                                    }
                                }
                            }
                            DetailsViewAction::OpenUrl { url, label } => {
                                if let Err(e) = open::that(&url) {
                                    self.set_toast(format!("Failed to open browser: {e}"), true);
                                } else if let Some(site_name) = label {
                                    let msg = if site_name == "Cinejoy" {
                                        if url.starts_with("https://cinejoy.pk/watch/") {
                                            "Opened Cinejoy direct play page".to_string()
                                        } else {
                                            "Opened Cinejoy home (TMDB ID unavailable)".to_string()
                                        }
                                    } else {
                                        format!("Opened {site_name} in browser")
                                    };
                                    self.set_toast(msg, false);
                                }
                            }
                            DetailsViewAction::TrailerFallback { url, message } => {
                                if let Err(e) = open::that(&url) {
                                    self.set_toast(format!("Failed to open browser: {e}"), true);
                                } else {
                                    self.set_toast(message, false);
                                }
                            }
                            DetailsViewAction::BrowseGenre(genre) => {
                                keep_open = false;
                                self.active_tab = ActiveTab::Discover;
                                self.selected_genre = genre;
                                self.discover_page = 1;
                                self.discover_items.clear();
                                self.autocomplete_visible = false;
                                self.start_discover_or_search(&ctx, 1, false);
                            }
                            DetailsViewAction::ToggleIsAnime(new_is_anime) => {
                                let imdb_id = details_state.item.imdb_id.clone();
                                let tmdb_id = details_state.item.tmdb_id;
                                let media_type = details_state.item.media_type.clone();
                                let title = details_state.item.title.clone();
                                details_state.item.is_anime = new_is_anime;
                                self.rec_anime_check_attempted
                                    .insert(details_state.item.unique_key());
                                for existing in &mut self.discover_items {
                                    if (!imdb_id.trim().is_empty()
                                        && existing.imdb_id.eq_ignore_ascii_case(imdb_id.trim()))
                                        || (tmdb_id > 0
                                            && existing.tmdb_id == tmdb_id
                                            && existing.media_type == media_type)
                                    {
                                        existing.is_anime = new_is_anime;
                                    }
                                }
                                let mut saved_ok = !details_state.in_library;
                                if details_state.in_library {
                                    if let Some(ref db) = self.db {
                                        match db.set_entry_is_anime(
                                            &imdb_id,
                                            tmdb_id,
                                            &media_type,
                                            new_is_anime,
                                        ) {
                                            Ok(_) => {
                                                saved_ok = true;
                                                self.schedule_google_drive_sync(&ctx);
                                            }
                                            Err(e) => self.set_toast(e, true),
                                        }
                                    }
                                }
                                self.refresh_library();
                                self.recommendation_shelves.clear();
                                self.loaded_rec_signature.clear();
                                self.pending_rec_signature = None;
                                self.maybe_refresh_recommendations(&ctx);
                                if saved_ok {
                                    let label = if new_is_anime {
                                        "Anime"
                                    } else if media_type == "movie" {
                                        "Movie"
                                    } else {
                                        "Web Series"
                                    };
                                    self.set_toast(format!("Marked '{title}' as {label}."), false);
                                }
                            }
                        }
                    }

                    if keep_open {
                        if details_state.trailer_fullscreen {
                            self.trailer_fullscreen_owned = true;
                            win32_frameless::set_allow_fullscreen(true);
                        } else if self.trailer_fullscreen_owned {
                            win32_frameless::set_allow_fullscreen(false);
                            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                            self.trailer_fullscreen_owned = false;
                            self.post_maximize_strip_pending = true;
                        }
                        self.active_details = Some(details_state);
                    } else {
                        if self.trailer_fullscreen_owned || details_state.trailer_fullscreen {
                            win32_frameless::set_allow_fullscreen(false);
                            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                            self.trailer_fullscreen_owned = false;
                            self.post_maximize_strip_pending = true;
                        }
                        details_state.close_trailer();
                        let artwork_url = Self::details_artwork_url(&details_state.item);
                        self.details_exit_anim = Some(DetailsExitAnim {
                            target_rect: details_state.origin_rect,
                            artwork_url,
                            started_at: Instant::now(),
                        });
                        ctx.request_repaint();
                    }
                    return;
                }

                if self.trailer_fullscreen_owned {
                    win32_frameless::set_allow_fullscreen(false);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                    self.trailer_fullscreen_owned = false;
                    self.post_maximize_strip_pending = true;
                }

                self.render_main_workspace(&ctx, ui);

                if let Some(exit) = self.details_exit_anim.take() {
                    let raw_t = (Instant::now()
                        .saturating_duration_since(exit.started_at)
                        .as_secs_f32()
                        / 0.18)
                        .clamp(0.0, 1.0);
                    if raw_t < 1.0 {
                        let eased = theme::ease_out_cubic(raw_t);
                        let panel_rect = ui.max_rect();
                        ui.set_clip_rect(panel_rect);

                        let target_rect = exit.target_rect.unwrap_or_else(|| {
                            Rect::from_center_size(panel_rect.center(), panel_rect.size() * 0.25)
                        });
                        let morph_rect = Rect::from_min_max(
                            panel_rect.min.lerp(target_rect.min, eased),
                            panel_rect.max.lerp(target_rect.max, eased),
                        );
                        let collapse_rounding = CornerRadius::same(12);

                        let card_alpha = ((1.0 - eased) * 245.0).round() as u8;
                        let card_fill = Color32::from_rgba_unmultiplied(
                            theme::BG_WINDOW.r(),
                            theme::BG_WINDOW.g(),
                            theme::BG_WINDOW.b(),
                            card_alpha,
                        );
                        let exit_painter = ui.painter().with_clip_rect(morph_rect.intersect(panel_rect));
                        exit_painter.rect_filled(morph_rect, collapse_rounding, card_fill);

                        if !exit.artwork_url.is_empty() {
                            let tid_opt = self
                                .image_cache
                                .get_cached("w500", &exit.artwork_url)
                                .or_else(|| self.image_cache.get_cached("w342", &exit.artwork_url))
                                .or_else(|| {
                                    self.image_cache.get_cached("w1280", &exit.artwork_url)
                                })
                                .or_else(|| {
                                    self.image_cache.get_cached("banner", &exit.artwork_url)
                                })
                                .or_else(|| {
                                    self.image_cache.get_cached("w780", &exit.artwork_url)
                                });
                            if let Some(tid) = tid_opt {
                                let tex_alpha = ((1.0 - eased) * 230.0).round() as u8;
                                let uv = crate::ui::details_modal::cover_uv_rect(
                                    &ctx,
                                    tid,
                                    morph_rect,
                                );
                                exit_painter.add(egui::Shape::Rect(
                                    egui::epaint::RectShape::filled(
                                        morph_rect,
                                        collapse_rounding,
                                        Color32::from_rgba_unmultiplied(255, 255, 255, tex_alpha),
                                    )
                                    .with_texture(tid, uv),
                                ));
                            }
                        }

                        let border_alpha = ((1.0 - eased) * 200.0).round() as u8;
                        ui.painter().rect_stroke(
                            morph_rect,
                            collapse_rounding,
                            Stroke::new(
                                1.0,
                                Color32::from_rgba_unmultiplied(
                                    theme::BORDER_SUBTLE.r(),
                                    theme::BORDER_SUBTLE.g(),
                                    theme::BORDER_SUBTLE.b(),
                                    border_alpha,
                                ),
                            ),
                            egui::StrokeKind::Inside,
                        );
                        self.details_exit_anim = Some(exit);
                        ctx.request_repaint();
                    }
                }
            });

        // Floating Translucent Top Bar (layered over hero/content)
        let (search_rect, genres_rect, _search_active) = if !is_trailer_fullscreen && self.active_details.is_none() {
            self.render_floating_top_bar(&ctx, search_id)
        } else {
            (None, None, false)
        };

        // Floating Genres popover & autocomplete popup over content
        self.render_genres_popover(&ctx, genres_rect);
        self.render_autocomplete_popup(&ctx, search_rect);

        // Settings Modal
        if let Some(mut settings_state) = self.settings_modal.take() {
            settings_state.drive_connected = self.drive_connected;
            settings_state.drive_connecting = self.drive_connecting;
            settings_state.drive_syncing = self.drive_sync_in_progress;
            settings_state.drive_last_synced = self.drive_last_synced.clone();
            settings_state.drive_account_email = self.drive_account_email.clone();
            settings_state.drive_error = self.drive_sync_error.clone();

            let settings_action = render_settings_modal(
                &ctx,
                &mut settings_state,
                &self.config,
                &self.update_status,
                self.last_update_check.as_deref(),
                self.is_portable,
            );
            let mut keep_open = true;

            if let Some(act) = settings_action {
                match act {
                    SettingsModalAction::Close => {
                        keep_open = false;
                    }
                    SettingsModalAction::CheckForUpdates => {
                        settings_state.error_message = None;
                        self.start_update_check(&ctx, false);
                    }
                    SettingsModalAction::DownloadUpdate(info) => {
                        settings_state.error_message = None;
                        self.start_update_download(&ctx, info);
                    }
                    SettingsModalAction::InstallUpdate => {
                        if let UpdateStatus::ReadyToInstall {
                            ref info,
                            ref local_path,
                        } = self.update_status
                        {
                            if let Err(err) = updater::launch_installer_and_exit(
                                info,
                                local_path,
                                &self.config.base_dir,
                                &ctx,
                            ) {
                                settings_state.error_message = Some(err.clone());
                                self.set_toast(err, true);
                            }
                        }
                    }
                    SettingsModalAction::Save {
                        tmdb_api_key,
                        omdb_api_key,
                        region,
                        developer_mode,
                        google_client_id,
                        google_client_secret,
                        google_drive_auto_sync,
                    } => {
                        let old_tmdb = self.config.tmdb_api_key.clone();
                        let old_omdb = self.config.omdb_api_key.clone();
                        let old_region = self.config.region.clone();
                        match self.config.save_all_settings(
                            &tmdb_api_key,
                            &omdb_api_key,
                            &region,
                            developer_mode,
                            &google_client_id,
                            &google_client_secret,
                            google_drive_auto_sync,
                        ) {
                            Ok(()) => {
                                keep_open = false;
                                self.set_toast(
                                    format!(
                                        "Settings saved (Region: {}).",
                                        self.config.region
                                    ),
                                    false,
                                );
                                if old_tmdb != self.config.tmdb_api_key
                                    || old_omdb != self.config.omdb_api_key
                                    || old_region != self.config.region
                                    || self.discover_items.is_empty()
                                {
                                    self.start_discover_or_search(&ctx, 1, false);
                                }
                            }
                            Err(err) => {
                                settings_state.error_message = Some(err);
                            }
                        }
                    }
                    SettingsModalAction::ConnectGoogleDrive {
                        google_client_id,
                        google_client_secret,
                        google_drive_auto_sync,
                    } => {
                        if google_client_id.trim().is_empty() {
                            self.drive_sync_error = Some(
                                "Enter your Google OAuth Client ID before connecting.".to_string(),
                            );
                        } else {
                            match self.config.save_google_drive_settings(
                                &google_client_id,
                                &google_client_secret,
                                google_drive_auto_sync,
                            ) {
                                Ok(()) => {
                                    self.start_google_drive_connect(
                                        &ctx,
                                        self.config.google_client_id.clone(),
                                        self.config.google_client_secret.clone(),
                                    );
                                }
                                Err(err) => {
                                    self.drive_sync_error = Some(err);
                                }
                            }
                        }
                    }
                    SettingsModalAction::SyncGoogleDriveNow => {
                        self.start_google_drive_sync(&ctx, true);
                    }
                    SettingsModalAction::DisconnectGoogleDrive => {
                        self.disconnect_google_drive();
                    }
                    SettingsModalAction::ExportJson => {
                        self.trigger_export_json();
                    }
                    SettingsModalAction::ImportJson => {
                        self.trigger_import_json(&ctx);
                    }
                    SettingsModalAction::ClearImageCache => {
                        match self.image_cache.clear_disk_cache() {
                            Ok((count, bytes)) => {
                                settings_state.cache_file_count = 0;
                                settings_state.cache_bytes = 0;
                                settings_state.error_message = None;
                                let mb = bytes as f64 / (1024.0 * 1024.0);
                                self.set_toast(
                                    format!("Cleared {count} cached images ({mb:.2} MB)."),
                                    false,
                                );
                            }
                            Err(err) => {
                                settings_state.error_message = Some(err);
                            }
                        }
                    }
                }
            }

            if keep_open {
                self.settings_modal = Some(settings_state);
            }
        }

        // Update / What's New Modals (shown cleanly after boot splash completes)
        if self.boot_started_at.is_none() {
            if self.active_update_modal.is_none() && self.settings_modal.is_none() {
                if let Some(pending) = self.deferred_whats_new.take() {
                    self.active_update_modal = Some(UpdateModalState::WhatsNew(pending));
                } else if let Some(info) = self.deferred_update_available.take() {
                    self.active_update_modal = Some(UpdateModalState::Available(info));
                }
            }

            if let Some(modal_state) = self.active_update_modal.clone() {
                if let Some(act) = render_update_modal(&ctx, &modal_state) {
                    match act {
                        UpdateModalAction::DownloadAndInstall(info) => {
                            self.start_update_download(&ctx, info);
                        }
                        UpdateModalAction::RemindMeLater => {
                            self.active_update_modal = None;
                        }
                        UpdateModalAction::SkipThisVersion(version) => {
                            self.updater_state.skipped_version = Some(version);
                            let _ = updater::save_updater_state(
                                &self.config.base_dir,
                                &self.updater_state,
                            );
                            self.active_update_modal = None;
                        }
                        UpdateModalAction::CancelDownload => {
                            if let Some(flag) = self.update_download_cancel.take() {
                                flag.store(true, Ordering::Relaxed);
                            }
                            if let UpdateStatus::Downloading { info, .. } =
                                self.update_status.clone()
                            {
                                self.update_status = UpdateStatus::Available(info);
                            }
                            self.active_update_modal = None;
                        }
                        UpdateModalAction::DismissWhatsNew => {
                            updater::clear_pending_whats_new(&self.config.base_dir);
                            self.updater_state.last_seen_version =
                                Some(updater::current_version().to_string());
                            let _ = updater::save_updater_state(
                                &self.config.base_dir,
                                &self.updater_state,
                            );
                            self.active_update_modal = None;
                        }
                    }
                }
            }
        }

        if let Some(boot_frame) = active_boot_frame {
            boot_splash::render_boot_splash(&ctx, &boot_frame, &self.boot_config);
        }
    }
}

fn pill_btn_ui_helper(ui: &mut egui::Ui, btn: egui::Button<'_>) -> egui::Response {
    ui.add(btn).on_hover_cursor(CursorIcon::PointingHand)
}

fn init_startup_updater_state(
    data_dir: &std::path::Path,
    current_ver: &str,
) -> (UpdaterPersistedState, Option<PendingWhatsNew>, bool) {
    let mut updater_state = updater::load_updater_state(data_dir);
    let current_norm = updater::normalize_version_str(current_ver);

    if let Some(pending) = updater::load_pending_whats_new(data_dir) {
        if updater::normalize_version_str(&pending.version) == current_norm {
            return (updater_state, Some(pending), false);
        }
    }

    if let Some(ref prev) = updater_state.last_seen_version {
        if updater::is_newer_version(prev, current_ver) {
            return (updater_state, None, true);
        }
    } else {
        updater_state.last_seen_version = Some(current_ver.to_string());
        let _ = updater::save_updater_state(data_dir, &updater_state);
    }

    (updater_state, None, false)
}

#[derive(Debug, Clone)]
struct RecommendationGroup {
    shelf_key: String,
    category: MediaCategory,
    anchors: Vec<MediaItem>,
    is_hero_fallback: bool,
}

fn category_slug(category: MediaCategory) -> &'static str {
    match category {
        MediaCategory::All => "all",
        MediaCategory::Movies => "movies",
        MediaCategory::WebSeries => "web_series",
        MediaCategory::Anime => "anime",
    }
}

fn resolve_anchor_genres_sync(anchor: &MediaItem) -> Vec<MediaGenre> {
    let mut out = Vec::new();
    for g in &anchor.genres {
        if let Some(mapped) = MediaGenre::from_name(g) {
            if mapped != MediaGenre::All && !out.contains(&mapped) {
                out.push(mapped);
            }
        }
    }
    if out.is_empty() {
        out = infer_genres_from_seed_titles(&anchor.title, anchor.badge_category());
    }
    if out.is_empty() && anchor.is_anime {
        out.push(MediaGenre::Animation);
    }
    out
}

fn compute_group_shared_genre(anchor_genres: &[Vec<MediaGenre>]) -> Option<MediaGenre> {
    let mut shared: Option<MediaGenre> = None;
    for list in anchor_genres {
        if let Some(&primary) = list.iter().find(|&&g| g != MediaGenre::All) {
            match shared {
                None => shared = Some(primary),
                Some(existing) if existing == primary => {}
                Some(_) => return None,
            }
        }
    }
    shared
}

fn derive_recommendation_groups(
    watching_entries: &[LibraryEntry],
    discover_items: &[MediaItem],
    library_statuses: &LibraryStatusIndex,
    hero_index: usize,
    view_category: MediaCategory,
) -> Vec<RecommendationGroup> {
    if !watching_entries.is_empty() {
        let mut buckets: [Vec<&LibraryEntry>; 3] = [Vec::new(), Vec::new(), Vec::new()];
        for entry in watching_entries {
            let cat = entry.to_media_item().badge_category();
            if view_category != MediaCategory::All && cat != view_category {
                continue;
            }
            match cat {
                MediaCategory::Movies => buckets[0].push(entry),
                MediaCategory::WebSeries => buckets[1].push(entry),
                MediaCategory::Anime => buckets[2].push(entry),
                MediaCategory::All => {}
            }
        }

        let mut groups_with_ts: Vec<(String, RecommendationGroup)> = Vec::new();
        let cat_order = [
            MediaCategory::Movies,
            MediaCategory::WebSeries,
            MediaCategory::Anime,
        ];
        for (idx, mut list) in buckets.into_iter().enumerate() {
            if list.is_empty() {
                continue;
            }
            list.sort_by(|a, b| b.date_updated.cmp(&a.date_updated));
            let newest_ts = list[0].date_updated.clone();
            let cat = cat_order[idx];
            groups_with_ts.push((
                newest_ts,
                RecommendationGroup {
                    shelf_key: format!("cat:{}", category_slug(cat)),
                    category: cat,
                    anchors: list.into_iter().map(LibraryEntry::to_media_item).collect(),
                    is_hero_fallback: false,
                },
            ));
        }

        groups_with_ts.sort_by(|a, b| b.0.cmp(&a.0));
        return groups_with_ts.into_iter().map(|(_, g)| g).collect();
    }

    // Fallback: single shelf anchored on active Hero Spotlight item when Watching is empty
    let visible: Vec<&MediaItem> = discover_items
        .iter()
        .filter(|it| !library_statuses.is_completed(it))
        .collect();
    if visible.is_empty() {
        return Vec::new();
    }
    let idx = hero_index.min(visible.len().saturating_sub(1));
    let hero = visible[idx].clone();
    vec![RecommendationGroup {
        shelf_key: format!("hero:{}", hero.unique_key()),
        category: hero.badge_category(),
        anchors: vec![hero],
        is_hero_fallback: true,
    }]
}

fn compute_rec_signature(groups: &[RecommendationGroup], view_category: MediaCategory) -> String {
    let view_slug = category_slug(view_category);
    let group_sigs: Vec<String> = groups
        .iter()
        .map(|g| {
            let anchor_parts: Vec<String> = g
                .anchors
                .iter()
                .map(|a| {
                    let g_slug = resolve_anchor_genres_sync(a)
                        .into_iter()
                        .next()
                        .map(|mg| mg.slug())
                        .unwrap_or("all");
                    format!("{}:{g_slug}", a.unique_key())
                })
                .collect();
            format!("{}[{}]", g.shelf_key, anchor_parts.join(","))
        })
        .collect();
    format!("{view_slug}|{}", group_sigs.join("|"))
}

fn format_sync_timestamp_for_ui(iso: &str) -> String {
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(iso.trim()) {
        dt.with_timezone(&chrono::Local)
            .format("%Y-%m-%d %H:%M")
            .to_string()
    } else {
        iso.trim().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Modifiers, Pos2, RawInput, Rect, Shape};

    fn test_app(dir_name: &str) -> (CineVaultApp, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("{dir_name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let config = AppConfig::load_from_dir(dir.clone());
        let db = Database::open(&config.db_path).unwrap();
        let image_cache = ImageCache::new(config.image_cache_dir.clone()).unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let (tx, rx) = mpsc::channel();

        let app = CineVaultApp {
            config,
            db: Some(db),
            media_service: None,
            image_cache,
            runtime,
            tx,
            rx,
            active_tab: ActiveTab::Discover,
            category: MediaCategory::All,
            selected_genre: MediaGenre::All,
            search_input: String::new(),
            active_search_query: String::new(),
            debounce_deadline: None,
            discover_items: Vec::new(),
            discover_page: 1,
            discover_total_pages: 1,
            discover_loading: false,
            discover_loading_more: false,
            discover_error: None,
            discover_req_id: 0,
            discover_auto_fill_hops: 0,
            autocomplete_req_id: 0,
            autocomplete_items: Vec::new(),
            autocomplete_visible: false,
            autocomplete_selected: None,
            library_entries: Vec::new(),
            continue_watching_entries: Vec::new(),
            library_status_index: LibraryStatusIndex::default(),
            library_total_count: 0,
            library_status_counts: HashMap::new(),
            library_status_filter: None,
            library_search_query: String::new(),
            library_sort: LibrarySort::DateAdded,
            active_details: None,
            details_exit_anim: None,
            page_slide_transition: None,
            trailer_fullscreen_owned: false,
            details_req_id: 0,
            settings_modal: None,
            toast: None,
            initial_load_started: true,
            post_maximize_strip_pending: false,
            was_minimized: false,
            boot_started_at: None,
            boot_config: BootConfig::default(),
            update_status: UpdateStatus::Idle,
            last_update_check: None,
            is_portable: true,
            active_update_modal: None,
            deferred_whats_new: None,
            deferred_update_available: None,
            update_download_cancel: None,
            updater_state: UpdaterPersistedState::default(),
            needs_whats_new_tag_fetch: false,
            hero_index: 0,
            hovered_card_id: None,
            genres_popover_open: false,
            spotlight_enriched_keys: HashSet::new(),
            resolved_hero_backdrops: HashMap::new(),
            hero_backdrop_in_flight: HashSet::new(),
            recommendation_shelves: Vec::new(),
            loaded_rec_signature: String::new(),
            pending_rec_signature: None,
            rec_genre_lookup_attempted: HashSet::new(),
            rec_anime_check_attempted: HashSet::new(),
            drive_connected: false,
            drive_connecting: false,
            drive_sync_in_progress: false,
            drive_sync_pending_rerun: false,
            drive_sync_debounce_deadline: None,
            drive_last_synced: None,
            drive_account_email: None,
            drive_sync_error: None,
        };
        (app, dir)
    }

    fn collect_text_rects(shapes: &[egui::epaint::ClippedShape]) -> Vec<(String, Rect)> {
        fn walk(shape: &Shape, out: &mut Vec<(String, Rect)>) {
            match shape {
                Shape::Vec(children) => {
                    for ch in children {
                        walk(ch, out);
                    }
                }
                Shape::Text(ts) if !ts.galley.text().is_empty() => {
                    let rect = ts.visual_bounding_rect();
                    if rect.is_finite() {
                        out.push((ts.galley.text().to_string(), rect));
                    }
                }
                _ => {}
            }
        }
        let mut out = Vec::new();
        for cs in shapes {
            walk(&cs.shape, &mut out);
        }
        out
    }

    fn sample_series(imdb_id: &str, title: &str) -> MediaItem {
        MediaItem {
            imdb_id: imdb_id.to_string(),
            tmdb_id: 0,
            media_type: "tv".to_string(),
            is_anime: false,
            title: title.to_string(),
            original_title: title.to_string(),
            tagline: String::new(),
            overview: "Synopsis".to_string(),
            release_year: "2024".to_string(),
            poster_path: String::new(),
            backdrop_path: String::new(),
            imdb_rating: 8.6,
            tmdb_rating: 0.0,
            data_source: "IMDb".to_string(),
            genres: vec!["Drama".to_string(), "Sci-Fi".to_string()],
            runtime: 45,
            total_seasons: 2,
            total_episodes: 10,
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
    fn floating_top_bar_ctrl_k_and_genres_popover_work_without_overflow() {
        let (mut app, dir) = test_app("cinevault_app_topbar_test");
        app.discover_items = vec![sample_series("tt9000001", "Severance")];

        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let search_id = egui::Id::unique("global_search_input");

        // 1. Render floating top bar at min width 1024x680 and verify items + no standalone Export/Import
        let mut text_rects = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1024.0, 680.0))),
                    ..Default::default()
                },
                |ui| {
                    let _ = app.render_floating_top_bar(ui.ctx(), search_id);
                },
            );
            text_rects = collect_text_rects(&out.shapes);
            out.textures_delta.clear();
        }

        let texts: Vec<&str> = text_rects.iter().map(|(t, _)| t.as_str()).collect();
        assert!(texts.contains(&"CINEVAULT"));
        assert!(texts.contains(&"Discover"));
        assert!(texts.contains(&"My Library"));
        assert!(texts.contains(&"Movies"));
        assert!(texts.contains(&"Web Series"));
        assert!(texts.contains(&"Anime"));
        assert!(texts.contains(&"Ctrl+K"));
        assert!(texts.contains(&"⚙"));
        assert!(!texts.contains(&"NATIVE"));
        assert!(!texts.contains(&"Export JSON"));
        assert!(!texts.contains(&"Import JSON"));
        for (label, rect) in &text_rects {
            assert!(
                rect.right() <= 1024.0 - 8.0,
                "top bar text '{label}' overflowed at 1024px: {rect:?}"
            );
        }

        // 2. Verify Ctrl+K focuses search and switches back to Discover from Library
        app.active_tab = ActiveTab::Library;
        let mut ctrl_k_out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 860.0))),
                events: vec![egui::Event::Key {
                    key: Key::K,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::CTRL,
                }],
                ..Default::default()
            },
            |ui| {
                let ctx_inner = ui.ctx().clone();
                if app.settings_modal.is_none()
                    && ctx_inner.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::K))
                {
                    app.active_tab = ActiveTab::Discover;
                    app.genres_popover_open = false;
                    app.close_active_details();
                    ctx_inner.memory_mut(|m| m.request_focus(search_id));
                }
                let _ = app.render_floating_top_bar(&ctx_inner, search_id);
            },
        );
        ctrl_k_out.textures_delta.clear();
        // Run one settle frame so egui commits focus to search_id
        let mut focus_out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 860.0))),
                ..Default::default()
            },
            |ui| {
                let _ = app.render_floating_top_bar(ui.ctx(), search_id);
            },
        );
        focus_out.textures_delta.clear();
        assert_eq!(app.active_tab, ActiveTab::Discover);
        assert!(ctx.memory(|m| m.has_focus(search_id)));

        // 3. Verify Genres popover renders all genres when opened
        app.genres_popover_open = true;
        let mut genre_texts = Vec::new();
        for _ in 0..2 {
            let mut genres_out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 860.0))),
                    ..Default::default()
                },
                |ui| {
                    let (_, g_rect, _) = app.render_floating_top_bar(ui.ctx(), search_id);
                    app.render_genres_popover(ui.ctx(), g_rect);
                },
            );
            genre_texts = collect_text_rects(&genres_out.shapes)
                .into_iter()
                .map(|(t, _)| t)
                .collect();
            genres_out.textures_delta.clear();
        }
        assert!(genre_texts.iter().any(|t| t == "Filter by Genre"));
        assert!(genre_texts.iter().any(|t| t == "Sci-Fi"));
        assert!(genre_texts.iter().any(|t| t == "Action"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn end_to_end_status_increment_episode_and_json_roundtrip() {
        let (mut app, dir) = test_app("cinevault_app_e2e_test");
        let ctx = egui::Context::default();
        let item = sample_series("tt9000002", "Andor");

        // 1. Add to library as Watching
        app.handle_set_discover_status(&ctx, &item, WatchStatus::Watching);
        assert_eq!(app.library_total_count, 1);
        assert_eq!(app.continue_watching_entries.len(), 1);
        assert_eq!(app.continue_watching_entries[0].current_episode, 0);

        // 2. Increment episode (+1 Ep)
        app.handle_increment_episode(&ctx, &item.imdb_id, item.tmdb_id, &item.media_type);
        assert_eq!(app.continue_watching_entries[0].current_episode, 1);

        // 3. Update status to WatchLater removes from Continue Watching
        app.db
            .as_ref()
            .unwrap()
            .update_status_by_identity(&item.imdb_id, item.tmdb_id, &item.media_type, WatchStatus::WatchLater)
            .unwrap();
        app.refresh_library();
        assert_eq!(app.library_total_count, 1);
        assert!(app.continue_watching_entries.is_empty());

        // 4. Export JSON -> wipe -> Import JSON
        let export_path = dir.join("backup.json");
        let exported = app.db.as_ref().unwrap().export_json(&export_path).unwrap();
        assert_eq!(exported, 1);
        app.db
            .as_ref()
            .unwrap()
            .remove_entry_by_identity(&item.imdb_id, item.tmdb_id, &item.media_type)
            .unwrap();
        app.refresh_library();
        assert_eq!(app.library_total_count, 0);

        let (imported, skipped) = app.db.as_mut().unwrap().import_json(&export_path).unwrap();
        assert_eq!((imported, skipped), (1, 0));
        app.refresh_library();
        assert_eq!(app.library_total_count, 1);
        assert_eq!(app.library_entries[0].current_episode, 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn google_drive_debounce_sync_reload_and_disconnect_preserve_db() {
        let (mut app, dir) = test_app("cinevault_app_gd_sync_test");
        let ctx = egui::Context::default();
        let item = sample_series("tt9000010", "Dark");

        // Disconnected -> local mutations do not schedule sync
        app.handle_set_discover_status(&ctx, &item, WatchStatus::Watching);
        assert!(app.drive_sync_debounce_deadline.is_none());

        // Connected + auto_sync true -> local mutation schedules ~3.5s debounce
        let tokens = google_drive::GoogleDriveTokens {
            access_token: "ya29.test".to_string(),
            refresh_token: "1//rt".to_string(),
            expires_at_epoch: 2_000_000_000,
            account_email: "viewer@gmail.com".to_string(),
            ..Default::default()
        };
        google_drive::save_tokens(&app.config.google_tokens_path, &tokens).unwrap();
        app.drive_connected = true;
        app.config.google_drive_auto_sync = true;

        app.handle_increment_episode(&ctx, &item.imdb_id, item.tmdb_id, &item.media_type);
        assert!(app.drive_sync_debounce_deadline.is_some());

        // Auto-sync false -> does not schedule
        app.drive_sync_debounce_deadline = None;
        app.config.google_drive_auto_sync = false;
        app.handle_increment_episode(&ctx, &item.imdb_id, item.tmdb_id, &item.media_type);
        assert!(app.drive_sync_debounce_deadline.is_none());

        // Remote sync event reloads library & sets "Google Drive synced" toast
        let mut remote_entry = sample_series("tt9000011", "Silo").to_library_entry(WatchStatus::Watching);
        remote_entry.date_added = "2026-12-10T00:00:00Z".to_string();
        remote_entry.date_updated = "2026-12-10T01:00:00Z".to_string();
        let remote_payload = serde_json::to_string(&crate::db::ExportEnvelope {
            app: "CineVault".to_string(),
            version: 2,
            exported_at: "2026-12-10T01:00:00Z".to_string(),
            count: 1,
            items: vec![remote_entry],
            deleted_items: Vec::new(),
        })
        .unwrap();
        let (pulled, deleted, _) = app
            .db
            .as_mut()
            .unwrap()
            .merge_remote_sync(&remote_payload)
            .unwrap();
        assert_eq!((pulled, deleted), (1, 0));

        app.drive_sync_in_progress = true;
        let _ = app.tx.send(AppEvent::GoogleDriveSynced {
            manual: false,
            result: Ok(google_drive::DriveSyncSummary {
                pulled_updates: pulled,
                applied_deletes: deleted,
                synced_at: "2026-12-10T01:00:05Z".to_string(),
                account_email: "viewer@gmail.com".to_string(),
            }),
        });
        app.drain_events(&ctx);
        assert!(!app.drive_sync_in_progress);
        assert_eq!(app.library_total_count, 2);
        assert_eq!(
            app.toast.as_ref().map(|t| t.message.as_str()),
            Some("Google Drive synced")
        );

        // Disconnect removes tokens file without touching local DB entries
        app.disconnect_google_drive();
        assert!(!app.drive_connected);
        assert!(!app.config.google_tokens_path.exists());
        assert_eq!(app.db.as_ref().unwrap().counts_by_status().unwrap().0, 2);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn maybe_enrich_spotlight_hero_queues_all_top_five_missing_backdrops() {
        let (mut app, dir) = test_app("spotlight_top5_enrich");
        let ctx = egui::Context::default();
        app.media_service = Some(MediaService::new().unwrap());
        app.active_tab = ActiveTab::Discover;
        app.hero_index = 2;

        // Item 0: complete (has both overview & backdrop) -> should NOT be queued
        let mut item0 = sample_series("tt9100001", "Complete Slide 0");
        item0.backdrop_path = "/bd0.jpg".to_string();

        // Item 1: completed in library -> excluded from spotlight visible.take(5)
        let item1_completed = sample_series("tt9100002", "Completed Library Item");
        app.handle_set_discover_status(&ctx, &item1_completed, WatchStatus::Completed);

        // Items 2..=5: non-completed spotlight items missing backdrop_path -> ALL should be queued
        let item2 = sample_series("tt9100003", "Spotlight Slide 1");
        let item3 = sample_series("tt9100004", "Spotlight Slide 2");
        let item4 = sample_series("tt9100005", "Spotlight Slide 3");
        let item5 = sample_series("tt9100006", "Spotlight Slide 4");

        // Item 6: 6th non-completed item (beyond top 5) -> should NOT be queued
        let item6_beyond = sample_series("tt9100007", "Beyond Top 5");

        app.discover_items = vec![
            item0.clone(),
            item1_completed.clone(),
            item2.clone(),
            item3.clone(),
            item4.clone(),
            item5.clone(),
            item6_beyond.clone(),
        ];

        app.maybe_enrich_spotlight_hero(&ctx);

        assert!(!app.spotlight_enriched_keys.contains(&item0.unique_key()));
        assert!(!app
            .spotlight_enriched_keys
            .contains(&item1_completed.unique_key()));
        assert!(app.spotlight_enriched_keys.contains(&item2.unique_key()));
        assert!(app.spotlight_enriched_keys.contains(&item3.unique_key()));
        assert!(app.spotlight_enriched_keys.contains(&item4.unique_key()));
        assert!(app.spotlight_enriched_keys.contains(&item5.unique_key()));
        assert!(!app
            .spotlight_enriched_keys
            .contains(&item6_beyond.unique_key()));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn floating_top_bar_capsule_animates_smoothly_across_tabs() {
        let (mut app, dir) = test_app("top_bar_capsule_slide");
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let search_id = egui::Id::unique("test_global_search");
        let anim_id = egui::Id::unique("nav_capsule_slide_state");
        let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0));

        let run_top_bar = |app: &mut CineVaultApp| {
            let mut raw_input = egui::RawInput::default();
            raw_input.screen_rect = Some(viewport);
            let mut out = ctx.run_ui(raw_input, |ui| {
                app.render_floating_top_bar(ui.ctx(), search_id);
            });
            out.textures_delta.clear();
            ctx.data(|d| d.get_temp::<NavCapsuleAnimState>(anim_id))
                .expect("nav capsule animation state should be stored")
        };

        // 1. Initial render on Discover (idx 0) — two passes so egui settles layout sizing
        app.active_tab = ActiveTab::Discover;
        app.category = MediaCategory::All;
        let _ = run_top_bar(&mut app);
        let discover_state = run_top_bar(&mut app);
        assert_eq!(discover_state.target_idx, 0);
        assert!(discover_state.started_at.is_none());
        let discover_rect = discover_state.current_rect;
        assert!(discover_rect.width() > 0.0 && discover_rect.height() <= 32.0);
        assert!(discover_rect.min.x >= 0.0 && discover_rect.max.x <= viewport.width());
        assert!(discover_rect.min.y >= 0.0 && discover_rect.max.y <= 64.0);

        // 2. Switch to Movies (idx 2) -> starts 220ms animation from Discover rect
        app.category = MediaCategory::Movies;
        let start_movies = run_top_bar(&mut app);
        assert_eq!(start_movies.target_idx, 2);
        assert!(start_movies.started_at.is_some());
        assert_eq!(start_movies.from_rect, discover_rect);

        // Advance to ~110ms (mid-slide)
        ctx.data_mut(|d| {
            if let Some(mut s) = d.get_temp::<NavCapsuleAnimState>(anim_id) {
                s.started_at = Some(Instant::now() - std::time::Duration::from_millis(110));
                d.insert_temp(anim_id, s);
            }
        });
        let mid_movies = run_top_bar(&mut app);
        assert!(mid_movies.started_at.is_some());
        assert!(mid_movies.current_rect.center().x > discover_rect.center().x);
        assert!(mid_movies.current_rect.min.y >= 0.0 && mid_movies.current_rect.max.y <= 64.0);

        // 3. Redirect mid-animation to My Library (idx 1)
        let mid_flight_rect = mid_movies.current_rect;
        app.active_tab = ActiveTab::Library;
        let redirect_lib = run_top_bar(&mut app);
        assert_eq!(redirect_lib.target_idx, 1);
        assert!(redirect_lib.started_at.is_some());
        assert_eq!(redirect_lib.from_rect, mid_flight_rect);

        // Complete 260ms animation (>= 270ms elapsed)
        ctx.data_mut(|d| {
            if let Some(mut s) = d.get_temp::<NavCapsuleAnimState>(anim_id) {
                s.started_at = Some(Instant::now() - std::time::Duration::from_millis(270));
                d.insert_temp(anim_id, s);
            }
        });
        let settled_lib = run_top_bar(&mut app);
        assert_eq!(settled_lib.target_idx, 1);
        assert!(settled_lib.started_at.is_none());
        assert!(settled_lib.current_rect.center().x > discover_rect.center().x);
        assert!(settled_lib.current_rect.max.x <= viewport.width());
        assert!(settled_lib.current_rect.min.y >= 0.0 && settled_lib.current_rect.max.y <= 64.0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn win32_minmaxinfo_clamps_borderless_maximized_bounds_to_rc_work() {
        let zero = win32_frameless::POINT { x: 0, y: 0 };
        let mut mmi = win32_frameless::MINMAXINFO {
            pt_reserved: zero,
            pt_max_size: zero,
            pt_max_position: zero,
            pt_min_track_size: win32_frameless::POINT { x: 1024, y: 680 },
            pt_max_track_size: zero,
        };
        // Primary 1920x1080 with 48px bottom taskbar -> rcWork height = 1032
        let rc_monitor = win32_frameless::RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let rc_work = win32_frameless::RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1032,
        };
        win32_frameless::apply_work_area_minmax(&mut mmi, rc_monitor, rc_work);
        assert_eq!((mmi.pt_max_position.x, mmi.pt_max_position.y), (0, 0));
        assert_eq!((mmi.pt_max_size.x, mmi.pt_max_size.y), (1920, 1032));
        assert_eq!(
            (mmi.pt_max_track_size.x, mmi.pt_max_track_size.y),
            (1920, 1032)
        );
        assert_eq!(
            (mmi.pt_min_track_size.x, mmi.pt_min_track_size.y),
            (1024, 680)
        );

        // Secondary monitor with top-docked taskbar & negative X origin
        let rc_mon_2 = win32_frameless::RECT {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
        };
        let rc_work_2 = win32_frameless::RECT {
            left: -1920,
            top: 40,
            right: 0,
            bottom: 1080,
        };
        win32_frameless::apply_work_area_minmax(&mut mmi, rc_mon_2, rc_work_2);
        assert_eq!((mmi.pt_max_position.x, mmi.pt_max_position.y), (0, 40));
        assert_eq!((mmi.pt_max_size.x, mmi.pt_max_size.y), (1920, 1040));
        assert_eq!(
            (mmi.pt_max_track_size.x, mmi.pt_max_track_size.y),
            (1920, 1040)
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn win32_frameless_style_and_taskbar_restore_bounds_stay_within_rc_work() {
        const WS_POPUP: isize = 0x8000_0000_u32 as isize;
        const WS_CAPTION: isize = 0x00C0_0000;
        const WS_THICKFRAME: isize = 0x0004_0000;
        const WS_MAXIMIZEBOX: isize = 0x0001_0000;
        const WS_MINIMIZEBOX: isize = 0x0002_0000;
        const WS_SYSMENU: isize = 0x0008_0000;

        let styled = win32_frameless::apply_frameless_window_style(WS_POPUP | WS_CAPTION);
        assert_eq!(styled & WS_CAPTION, 0, "WS_CAPTION must stay stripped");
        assert_ne!(styled & WS_THICKFRAME, 0, "WS_THICKFRAME must stay enabled");
        assert_ne!(styled & WS_MAXIMIZEBOX, 0);
        assert_ne!(styled & WS_MINIMIZEBOX, 0);
        assert_ne!(styled & WS_SYSMENU, 0);

        let rc_work = win32_frameless::RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1032,
        };
        let mut wp = win32_frameless::WindowPos {
            hwnd: 1,
            hwnd_insert_after: 0,
            x: 0,
            y: 0,
            cx: 1920,
            cy: 1080,
            flags: 0,
        };
        win32_frameless::apply_work_area_window_pos(&mut wp, rc_work);
        assert_eq!((wp.x, wp.y, wp.cx, wp.cy), (0, 0, 1920, 1032));

        let mut wp_nosize = win32_frameless::WindowPos {
            hwnd: 1,
            hwnd_insert_after: 0,
            x: 10,
            y: 10,
            cx: 500,
            cy: 500,
            flags: 0x0001, // SWP_NOSIZE
        };
        win32_frameless::apply_work_area_window_pos(&mut wp_nosize, rc_work);
        assert_eq!((wp_nosize.x, wp_nosize.y, wp_nosize.cx, wp_nosize.cy), (10, 10, 500, 500));

        assert!(!win32_frameless::rect_extends_beyond_work_area(
            rc_work,
            rc_work
        ));
        assert!(win32_frameless::rect_extends_beyond_work_area(
            win32_frameless::RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            },
            rc_work
        ));
        assert!(win32_frameless::rect_extends_beyond_work_area(
            win32_frameless::RECT {
                left: -8,
                top: -8,
                right: 1928,
                bottom: 1040,
            },
            rc_work
        ));
    }

    #[test]
    fn directional_page_slide_transition_matches_capsule_direction_and_clips_cleanly() {
        let (mut app, dir) = test_app("page_slide_transition_test");
        app.discover_items = vec![sample_series("tt9200001", "Severance")];
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let search_id = egui::Id::unique("test_page_slide_search");
        let viewport = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 720.0));

        let run_frame = |app: &mut CineVaultApp, events: Vec<egui::Event>| {
            let mut panel_rect = Rect::NOTHING;
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(viewport),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE.fill(theme::BG_WINDOW))
                        .show(ui, |ui| {
                            panel_rect = ui.max_rect();
                            let ui_ctx = ui.ctx().clone();
                            app.render_main_workspace(&ui_ctx, ui);
                        });
                    let _ = app.render_floating_top_bar(ui.ctx(), search_id);
                },
            );
            let rects = collect_text_rects(&out.shapes);
            for cs in &out.shapes {
                if cs.clip_rect.is_finite() {
                    assert!(
                        cs.clip_rect.left() >= -1.0
                            && cs.clip_rect.right() <= viewport.width() + 1.0
                            && cs.clip_rect.top() >= -1.0
                            && cs.clip_rect.bottom() <= viewport.height() + 1.0,
                        "shape clip_rect overflowed viewport: {:?}",
                        cs.clip_rect
                    );
                }
            }
            out.textures_delta.clear();
            (rects, panel_rect)
        };

        let click_label = |app: &mut CineVaultApp, label: &str, rects: &[(String, Rect)]| {
            let pos = rects
                .iter()
                .find(|(t, _)| t == label)
                .unwrap_or_else(|| panic!("missing nav label '{label}'"))
                .1
                .center();
            let _ = run_frame(app, vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                let _ = run_frame(
                    app,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                );
            }
        };

        // 1. Warmup on Discover (idx 0)
        let _ = run_frame(&mut app, vec![]);
        let (rects0, _) = run_frame(&mut app, vec![]);
        assert_eq!(app.current_nav_page_index(), 0);

        // 2. Click Movies (idx 2) -> initiates PageSlideTransition with direction == 1.0
        click_label(&mut app, "Movies", &rects0);
        assert_eq!(app.current_nav_page_index(), 2);
        {
            let tr = app
                .page_slide_transition
                .as_ref()
                .expect("Discover -> Movies should start PageSlideTransition");
            assert_eq!((tr.from_idx, tr.to_idx), (0, 2));
            assert!((tr.direction - 1.0).abs() < f32::EPSILON);
        }

        // Mid-transition (~130ms of 260ms) renders both pages clipped cleanly
        if let Some(ref mut tr) = app.page_slide_transition {
            tr.started_at = Instant::now() - std::time::Duration::from_millis(130);
        }
        let _ = run_frame(&mut app, vec![]);
        assert!(app.page_slide_transition.is_some());

        // Complete transition (>= 280ms) clears PageSlideTransition
        if let Some(ref mut tr) = app.page_slide_transition {
            tr.started_at = Instant::now() - std::time::Duration::from_millis(280);
        }
        let (rects2, _) = run_frame(&mut app, vec![]);
        assert!(app.page_slide_transition.is_none());

        // 3. Click My Library (idx 1) from Movies (idx 2) -> direction == -1.0
        click_label(&mut app, "My Library", &rects2);
        assert_eq!(app.current_nav_page_index(), 1);
        {
            let tr = app
                .page_slide_transition
                .as_ref()
                .expect("Movies -> My Library should start PageSlideTransition");
            assert_eq!((tr.from_idx, tr.to_idx), (2, 1));
            assert!((tr.direction - (-1.0)).abs() < f32::EPSILON);
        }

        // Mid-transition renders Library + outgoing Discover cleanly without clipping overflow
        if let Some(ref mut tr) = app.page_slide_transition {
            tr.started_at = Instant::now() - std::time::Duration::from_millis(130);
        }
        let _ = run_frame(&mut app, vec![]);
        assert!(app.page_slide_transition.is_some());

        // Complete transition clears state
        if let Some(ref mut tr) = app.page_slide_transition {
            tr.started_at = Instant::now() - std::time::Duration::from_millis(280);
        }
        let _ = run_frame(&mut app, vec![]);
        assert!(app.page_slide_transition.is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn brand_lockup_renders_circular_logo_left_of_wordmark_and_navigates_home() {
        let (mut app, dir) = test_app("brand_lockup_logo_test");
        app.active_tab = ActiveTab::Library;
        app.category = MediaCategory::Anime;

        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let search_id = egui::Id::unique("brand_lockup_search");
        let viewport = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 720.0));

        let mut lockup_rect = Rect::NOTHING;
        let mut text_rects = Vec::new();
        let mut uploaded_texture = false;
        for _ in 0..2 {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(viewport),
                    ..Default::default()
                },
                |ui| {
                    let _ = search_id;
                    egui::Area::new(egui::Id::unique("brand_lockup_test_area"))
                        .fixed_pos(Pos2::new(16.0, 10.0))
                        .show(ui.ctx(), |ui| {
                            lockup_rect = app.render_brand_wordmark(&ctx, ui).rect;
                        });
                },
            );
            if !out.textures_delta.set.is_empty() {
                uploaded_texture = true;
            }
            text_rects = collect_text_rects(&out.shapes);
            out.textures_delta.clear();
        }
        let wordmark_rect = text_rects
            .iter()
            .find(|(t, _)| t == "CINEVAULT")
            .expect("expected CINEVAULT wordmark text")
            .1;
        // 26px logo + 8px gap sits strictly to the left of the wordmark
        assert!(
            lockup_rect.left() + 26.0 + 7.0 <= wordmark_rect.left(),
            "expected 26px logo + 8px gap to the left of CINEVAULT: lockup={lockup_rect:?}, wordmark={wordmark_rect:?}"
        );
        assert!(
            uploaded_texture,
            "expected embedded cinevault_logo.png texture upload"
        );

        // Click directly on the circular logo portion (left 13px of lockup_rect)
        let logo_click_pos = Pos2::new(lockup_rect.left() + 13.0, lockup_rect.center().y);
        for (pressed, moved_only) in [(false, true), (true, false), (false, false)] {
            let events = if moved_only {
                vec![egui::Event::PointerMoved(logo_click_pos)]
            } else {
                vec![
                    egui::Event::PointerMoved(logo_click_pos),
                    egui::Event::PointerButton {
                        pos: logo_click_pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ]
            };
            let mut click_out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(viewport),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::Area::new(egui::Id::unique("brand_lockup_test_area"))
                        .fixed_pos(Pos2::new(16.0, 10.0))
                        .show(ui.ctx(), |ui| {
                            let _ = app.render_brand_wordmark(&ctx, ui);
                        });
                },
            );
            click_out.textures_delta.clear();
        }
        assert_eq!(app.active_tab, ActiveTab::Discover);
        assert_eq!(app.category, MediaCategory::All);

        #[cfg(target_os = "windows")]
        {
            let (hbig, hsmall) = win32_frameless::get_or_create_app_hicons();
            assert_ne!(hbig, 0, "expected valid 32x32 HICON");
            assert_ne!(hsmall, 0, "expected valid 16x16 HICON");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recommendation_groups_and_signature_bucket_by_category_order_by_recency_and_fallback_to_hero() {
        let mut tv1 = sample_series("tt5000001", "The Mentalist");
        tv1.genres = vec!["Crime".to_string(), "Mystery".to_string()];
        let mut e_tv1 = tv1.to_library_entry(WatchStatus::Watching);
        e_tv1.date_updated = "2026-12-25T10:00:00Z".to_string();

        let mut tv2 = sample_series("tt5000003", "Dark");
        tv2.genres = vec!["Mystery".to_string()];
        let mut e_tv2 = tv2.to_library_entry(WatchStatus::Watching);
        e_tv2.date_updated = "2026-12-24T10:00:00Z".to_string();

        let mut movie = sample_series("tt5000002", "Dune: Part Two");
        movie.media_type = "movie".to_string();
        movie.genres = Vec::new(); // verify deterministic title-seed inference recovers SciFi
        let mut e_movie = movie.to_library_entry(WatchStatus::Watching);
        e_movie.date_updated = "2026-12-26T10:00:00Z".to_string();

        let mut anime = sample_series("tt5000005", "Pluto");
        anime.is_anime = true;
        anime.genres = vec!["Sci-Fi".to_string()];
        let mut e_anime = anime.to_library_entry(WatchStatus::Watching);
        e_anime.date_updated = "2026-12-23T10:00:00Z".to_string();

        let mut hero = sample_series("tt5000004", "Interstellar");
        hero.media_type = "movie".to_string();
        hero.genres = vec!["Science Fiction".to_string()];
        let statuses = LibraryStatusIndex::default();

        // 1. Dune: Part Two (Movie) + The Mentalist (Web Series) -> 2 separate shelves ordered by recency
        let two_shelves = derive_recommendation_groups(
            &[e_tv1.clone(), e_movie.clone()],
            &[hero.clone()],
            &statuses,
            0,
            MediaCategory::All,
        );
        assert_eq!(two_shelves.len(), 2);
        assert_eq!(two_shelves[0].category, MediaCategory::Movies);
        assert_eq!(two_shelves[1].category, MediaCategory::WebSeries);
        assert!(resolve_anchor_genres_sync(&two_shelves[0].anchors[0]).contains(&MediaGenre::SciFi));

        // 2. 2 Web Series (X, Y) -> 1 combined shelf
        let combined_tv = derive_recommendation_groups(
            &[e_tv2.clone(), e_tv1.clone()],
            &[hero.clone()],
            &statuses,
            0,
            MediaCategory::All,
        );
        assert_eq!(combined_tv.len(), 1);
        assert_eq!(combined_tv[0].category, MediaCategory::WebSeries);
        assert_eq!(combined_tv[0].anchors.len(), 2);
        assert_eq!(combined_tv[0].anchors[0].title, "The Mentalist");
        assert_eq!(combined_tv[0].anchors[1].title, "Dark");

        // 3. Mix of Movies + Web Series + Anime -> 3 separate shelves max
        let three_shelves = derive_recommendation_groups(
            &[e_anime, e_tv2, e_tv1, e_movie],
            &[hero.clone()],
            &statuses,
            0,
            MediaCategory::All,
        );
        assert_eq!(three_shelves.len(), 3);
        assert_eq!(three_shelves[0].category, MediaCategory::Movies);
        assert_eq!(three_shelves[1].category, MediaCategory::WebSeries);
        assert_eq!(three_shelves[2].category, MediaCategory::Anime);

        // Signature differs across tabs
        let sig_all = compute_rec_signature(&three_shelves, MediaCategory::All);
        let sig_movies = compute_rec_signature(&three_shelves, MediaCategory::Movies);
        assert_ne!(sig_all, sig_movies);

        // 4. Category tab filtering (Movies shows only the Movies shelf)
        let movies_only = derive_recommendation_groups(
            &three_shelves
                .iter()
                .flat_map(|g| g.anchors.iter().map(|a| a.to_library_entry(WatchStatus::Watching)))
                .collect::<Vec<_>>(),
            &[hero.clone()],
            &statuses,
            0,
            MediaCategory::Movies,
        );
        assert_eq!(movies_only.len(), 1);
        assert_eq!(movies_only[0].category, MediaCategory::Movies);

        // 5. Empty Watching falls back to active Hero Spotlight
        let hero_fallback = derive_recommendation_groups(
            &[],
            &[hero],
            &statuses,
            0,
            MediaCategory::All,
        );
        assert_eq!(hero_fallback.len(), 1);
        assert!(hero_fallback[0].is_hero_fallback);
        assert_eq!(hero_fallback[0].anchors[0].title, "Interstellar");
    }

    #[test]
    fn derive_recommendation_groups_splits_instant_death_mentalist_and_ghost_soldier() {
        let mut instant_death = sample_series("tt29927100", "My Instant Death Ability Is Overpowered");
        instant_death.is_anime = true;
        instant_death.genres = vec!["Animation".to_string(), "Fantasy".to_string()];
        let mut e_instant_death = instant_death.to_library_entry(WatchStatus::Watching);
        e_instant_death.date_updated = "2026-12-28T10:00:00Z".to_string();

        let mut mentalist = sample_series("tt1196946", "The Mentalist");
        mentalist.media_type = "tv".to_string();
        mentalist.is_anime = false;
        mentalist.genres = vec!["Crime".to_string(), "Drama".to_string()];
        let mut e_mentalist = mentalist.to_library_entry(WatchStatus::Watching);
        e_mentalist.date_updated = "2026-12-27T10:00:00Z".to_string();

        let mut ghost_soldier = sample_series("tt9990001", "Ghost Soldier");
        ghost_soldier.media_type = "movie".to_string();
        ghost_soldier.is_anime = false;
        ghost_soldier.genres = vec!["Action".to_string()];
        let mut e_ghost = ghost_soldier.to_library_entry(WatchStatus::Watching);
        e_ghost.date_updated = "2026-12-26T10:00:00Z".to_string();

        let shelves = derive_recommendation_groups(
            &[e_ghost, e_instant_death, e_mentalist],
            &[],
            &LibraryStatusIndex::default(),
            0,
            MediaCategory::All,
        );
        assert_eq!(shelves.len(), 3);
        let keys: Vec<&str> = shelves.iter().map(|s| s.shelf_key.as_str()).collect();
        assert_eq!(keys, vec!["cat:anime", "cat:web_series", "cat:movies"]);
        assert!(shelves[0].anchors[0].is_anime);
        assert!(!shelves[1].anchors[0].is_anime);
        assert_eq!(shelves[1].anchors[0].media_type, "tv");
        assert!(!shelves[2].anchors[0].is_anime);
        assert_eq!(shelves[2].anchors[0].media_type, "movie");
    }

    #[test]
    fn autocomplete_preserves_completed_items_and_renders_status_badges() {
        let (mut app, dir) = test_app("cinevault_autocomplete_completed_visible");
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let search_id = egui::Id::unique("global_search_input");
        let viewport = Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 860.0));

        let mut odyssey = sample_series("tt8800001", "The Odyssey");
        odyssey.media_type = "movie".to_string();
        app.handle_set_discover_status(&ctx, &odyssey, WatchStatus::Completed);

        app.active_tab = ActiveTab::Discover;
        app.search_input = "Odyssey".to_string();
        app.autocomplete_req_id = 1;
        let _ = app.tx.send(AppEvent::AutocompleteLoaded {
            req_id: 1,
            query: "Odyssey".to_string(),
            result: Ok(vec![odyssey.clone()]),
        });
        app.drain_events(&ctx);
        assert!(app.autocomplete_visible);
        assert_eq!(app.autocomplete_items.len(), 1);
        assert_eq!(app.autocomplete_items[0].title, "The Odyssey");

        // refresh_library() must NOT prune Completed items from autocomplete_items
        app.refresh_library();
        assert_eq!(app.autocomplete_items.len(), 1);
        assert!(app.autocomplete_visible);

        // Popup shows the Completed status pill badge
        let mut popup_texts = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(viewport),
                    ..Default::default()
                },
                |ui| {
                    let (s_rect, _, _) = app.render_floating_top_bar(ui.ctx(), search_id);
                    app.render_autocomplete_popup(ui.ctx(), s_rect);
                },
            );
            popup_texts = collect_text_rects(&out.shapes)
                .into_iter()
                .map(|(t, _)| t)
                .collect();
            out.textures_delta.clear();
        }
        assert!(popup_texts.iter().any(|t| t == "Completed"));
        assert!(
            popup_texts.iter().any(|t| t.contains("Odyssey")),
            "expected Odyssey in popup_texts={popup_texts:?}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn startup_updater_state_detects_first_install_pending_whats_new_and_manual_upgrade() {
        let dir1 = std::env::temp_dir().join(format!(
            "cinevault_startup_first_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir1);
        std::fs::create_dir_all(&dir1).unwrap();

        // 1. Brand-new first install records last_seen_version without showing What's New
        let (st1, wn1, fetch1) = init_startup_updater_state(&dir1, "0.1.20");
        assert_eq!(st1.last_seen_version.as_deref(), Some("0.1.20"));
        assert!(wn1.is_none());
        assert!(!fetch1);
        assert_eq!(
            updater::load_updater_state(&dir1).last_seen_version.as_deref(),
            Some("0.1.20")
        );

        // 2. Subsequent launch on same version does not trigger fetch or modal
        let (_st2, wn2, fetch2) = init_startup_updater_state(&dir1, "0.1.20");
        assert!(wn2.is_none());
        assert!(!fetch2);

        // 3. Manual MSI upgrade without pending JSON triggers tag fetch
        let (_st3, wn3, fetch3) = init_startup_updater_state(&dir1, "0.1.21");
        assert!(wn3.is_none());
        assert!(fetch3);

        // 4. In-app upgrade with matching pending_update_whats_new.json shows What's New immediately
        let pending = PendingWhatsNew {
            version: "0.1.21".to_string(),
            release_name: "CineVault v0.1.21".to_string(),
            release_notes: "## Highlights\n- Seamless updates".to_string(),
            published_at: "2026-12-29T00:00:00Z".to_string(),
        };
        updater::save_pending_whats_new(&dir1, &pending).unwrap();
        let (_st4, wn4, fetch4) = init_startup_updater_state(&dir1, "0.1.21");
        assert_eq!(wn4, Some(pending));
        assert!(!fetch4);

        let _ = std::fs::remove_dir_all(&dir1);
    }

    #[test]
    fn skipped_version_suppresses_silent_popup_but_allows_manual_check_and_cancel() {
        let (mut app, dir) = test_app("cinevault_updater_skip_cancel_test");
        let ctx = egui::Context::default();

        let info = ReleaseInfo {
            version: "0.1.21".to_string(),
            tag_name: "v0.1.21".to_string(),
            release_name: "CineVault v0.1.21".to_string(),
            release_notes: "## Fixes\n- Smoother updates".to_string(),
            published_at: "2026-12-29T00:00:00Z".to_string(),
            html_url: "https://example.com/release".to_string(),
            asset_name: "CineVault-0.1.21-x64.msi".to_string(),
            asset_download_url: "https://example.com/CineVault-0.1.21-x64.msi".to_string(),
            asset_size_bytes: 7_500_000,
            is_msi: true,
        };

        app.updater_state.skipped_version = Some("0.1.21".to_string());

        // Silent startup check suppresses modal when skipped_version matches
        let _ = app.tx.send(AppEvent::UpdateCheckFinished {
            silent: true,
            result: Ok(Some(info.clone())),
        });
        app.drain_events(&ctx);
        assert!(app.active_update_modal.is_none());
        assert_eq!(app.update_status, UpdateStatus::Available(info.clone()));

        // Manual check opens modal even if version was previously skipped
        let _ = app.tx.send(AppEvent::UpdateCheckFinished {
            silent: false,
            result: Ok(Some(info.clone())),
        });
        app.drain_events(&ctx);
        assert_eq!(
            app.active_update_modal,
            Some(UpdateModalState::Available(info.clone()))
        );

        // Download cancelled event restores Available state with no error toast
        app.update_status = UpdateStatus::Downloading {
            info: info.clone(),
            downloaded_bytes: 1_000_000,
            total_bytes: 7_500_000,
        };
        app.active_update_modal = Some(UpdateModalState::Downloading {
            info: info.clone(),
            downloaded_bytes: 1_000_000,
            total_bytes: 7_500_000,
        });
        app.toast = None;
        let _ = app.tx.send(AppEvent::UpdateDownloadCancelled);
        app.drain_events(&ctx);
        assert!(app.active_update_modal.is_none());
        assert_eq!(app.update_status, UpdateStatus::Available(info));
        assert!(app.toast.is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn floating_toast_renders_single_line_wide_pill_and_dismisses_on_close_click() {
        let (mut app, dir) = test_app("cinevault_toast_pill_test");
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let viewport = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 720.0));

        app.set_toast("Saved 'The Rockford Files' to My Library.", false);

        let mut toast_rect = Rect::NOTHING;
        for _ in 0..2 {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(viewport),
                    ..Default::default()
                },
                |ui| {
                    app.render_floating_toast(ui.ctx());
                },
            );
            toast_rect = out
                .shapes
                .iter()
                .filter_map(|cs| match &cs.shape {
                    Shape::Rect(rs) if rs.stroke.width > 0.0 => Some(rs.rect),
                    _ => None,
                })
                .max_by(|a, b| a.area().total_cmp(&b.area()))
                .unwrap_or(Rect::NOTHING);
            out.textures_delta.clear();
        }

        assert!(
            toast_rect.width() >= 260.0,
            "expected wide single-line toast rect >= 260px, got {toast_rect:?}"
        );
        assert!(
            toast_rect.height() <= 54.0,
            "expected single-line toast height <= 54px, got {toast_rect:?}"
        );
        assert!(
            toast_rect.right() > 1200.0 && toast_rect.bottom() > 640.0,
            "expected toast anchored bottom-right, got {toast_rect:?}"
        );

        // Click the right-aligned × dismiss button (18x18 centered inside pad_x=14)
        let close_pos = Pos2::new(toast_rect.right() - 14.0 - 9.0, toast_rect.center().y);
        let mut down_out = ctx.run_ui(
            RawInput {
                screen_rect: Some(viewport),
                events: vec![
                    egui::Event::PointerMoved(close_pos),
                    egui::Event::PointerButton {
                        pos: close_pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ui| {
                app.render_floating_toast(ui.ctx());
            },
        );
        down_out.textures_delta.clear();

        let mut up_out = ctx.run_ui(
            RawInput {
                screen_rect: Some(viewport),
                events: vec![
                    egui::Event::PointerMoved(close_pos),
                    egui::Event::PointerButton {
                        pos: close_pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ui| {
                app.render_floating_toast(ui.ctx());
            },
        );
        up_out.textures_delta.clear();

        assert!(
            app.toast.is_none(),
            "expected toast to clear cleanly when clicking × dismiss button"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
