use crate::config::AppConfig;
use crate::db::{Database, LibraryStatusIndex};
use crate::image_cache::ImageCache;
use crate::media_service::{hydrate_items_from_ratings_db, MediaService};
use crate::models::{
    format_timestamp, AppEvent, LibraryEntry, LibrarySort, MediaCategory, MediaGenre, MediaItem,
    WatchStatus,
};
use crate::ui::details_modal::{
    render_details_view, DetailsViewAction, DetailsViewState,
};
use crate::ui::discover::{render_discover_view, DiscoverUiAction, DiscoverViewState};
use crate::ui::library::{render_library_view, LibraryUiAction, LibraryViewState};
use crate::ui::settings_modal::{
    render_settings_modal, SettingsModalAction, SettingsModalState,
};
use crate::ui::theme;
use crate::updater::{self, ReleaseInfo, UpdateStatus};
use egui::{
    Align, Color32, CornerRadius, Key, Layout, Margin, Order, Pos2, Rect, RichText, Stroke,
};
use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    Discover,
    Library,
}

struct StatusToast {
    message: String,
    is_error: bool,
    expires_at: Instant,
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
    library_status_index: LibraryStatusIndex,
    library_total_count: usize,
    library_status_counts: HashMap<WatchStatus, usize>,
    library_status_filter: Option<WatchStatus>,
    library_search_query: String,
    library_sort: LibrarySort,

    // Inline details page & modals
    active_details: Option<DetailsViewState>,
    details_exit_started: Option<std::time::Instant>,
    trailer_fullscreen_owned: bool,
    details_req_id: u64,
    settings_modal: Option<SettingsModalState>,

    // Bottom status feedback
    toast: Option<StatusToast>,
    initial_load_started: bool,

    // In-app updater
    update_status: UpdateStatus,
    last_update_check: Option<String>,
    is_portable: bool,
}

impl CineVaultApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        theme::apply_theme(&cc.egui_ctx);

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
            library_status_index: LibraryStatusIndex::default(),
            library_total_count: 0,
            library_status_counts: HashMap::new(),
            library_status_filter: None,
            library_search_query: String::new(),
            library_sort: LibrarySort::DateAdded,
            active_details: None,
            details_exit_started: None,
            trailer_fullscreen_owned: false,
            details_req_id: 0,
            settings_modal: None,
            toast: None,
            initial_load_started: false,
            update_status: UpdateStatus::Idle,
            last_update_check: None,
            is_portable: updater::is_portable_mode(),
        };

        app.refresh_library();
        if let Some(err) = startup_error {
            app.set_toast(err, true);
        }

        Ok(app)
    }

    fn set_toast(&mut self, msg: impl Into<String>, is_error: bool) {
        self.toast = Some(StatusToast {
            message: msg.into(),
            is_error,
            expires_at: Instant::now() + Duration::from_secs(5),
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

            if let Ok(index) = db.status_index() {
                self.library_status_index = index;
            }

            if let Ok((total, counts)) = db.counts_by_status() {
                self.library_total_count = total;
                self.library_status_counts = counts;
            }
        }
        self.autocomplete_items
            .retain(|item| !self.library_status_index.is_completed(item));
        if self.autocomplete_items.is_empty() {
            self.autocomplete_visible = false;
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
        self.update_status = UpdateStatus::Downloading {
            info: info.clone(),
            downloaded_bytes: 0,
            total_bytes: info.asset_size_bytes,
        };
        let tx = self.tx.clone();
        let ctx_clone = ctx.clone();

        self.runtime.spawn(async move {
            let result = updater::download_update(info, tx.clone(), ctx_clone.clone()).await;
            let _ = tx.send(AppEvent::UpdateDownloadFinished { result });
            ctx_clone.request_repaint();
        });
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

    fn close_active_details(&mut self) {
        if let Some(mut details) = self.active_details.take() {
            details.close_trailer();
            self.details_exit_started = Some(Instant::now());
        }
    }

    fn open_details(&mut self, ctx: &egui::Context, item: MediaItem) {
        self.close_active_details();
        self.details_exit_started = None;
        let existing = self.db.as_ref().and_then(|db| {
            db.get_by_identity(&item.imdb_id, item.tmdb_id, &item.media_type)
                .ok()
                .flatten()
        });

        let mut details = DetailsViewState::from_media_item(item.clone(), existing.as_ref());

        let Some(service) = self.media_service.clone() else {
            details.is_loading_details = false;
            self.active_details = Some(details);
            return;
        };

        let merged_item = details.item.clone();
        self.active_details = Some(details);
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
                        let visible_autocomplete: Vec<MediaItem> = items
                            .into_iter()
                            .filter(|item| !self.library_status_index.is_completed(item))
                            .collect();
                        self.autocomplete_visible =
                            self.active_tab == ActiveTab::Discover && !visible_autocomplete.is_empty();
                        self.autocomplete_items = visible_autocomplete;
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
                                if details.in_library
                                    && (is_final || !full_item.imdb_id.trim().is_empty())
                                {
                                    if let Some(ref db) = self.db {
                                        if db.backfill_metadata_if_present(&full_item).is_ok() {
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
                            self.update_status = UpdateStatus::Available(info);
                            self.set_toast(format!("Update available: v{ver}"), false);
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
                }
                AppEvent::UpdateDownloadFinished { result } => match result {
                    Ok((info, local_path)) => {
                        let ver = info.version.clone();
                        self.update_status = UpdateStatus::ReadyToInstall { info, local_path };
                        self.set_toast(
                            format!("Update v{ver} downloaded and ready to install."),
                            false,
                        );
                    }
                    Err(err) => {
                        self.update_status = UpdateStatus::Error(err.clone());
                        self.set_toast(format!("Update download failed: {err}"), true);
                    }
                },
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

    fn render_top_bar(&mut self, ui: &mut egui::Ui) -> (Option<Rect>, bool) {
        let ctx = ui.ctx().clone();
        let search_id = egui::Id::unique("global_search_input");
        let mut search_box_rect: Option<Rect> = None;
        let mut search_active = false;

        // Ctrl+K shortcut focuses global search (when settings modal is not blocking)
        if self.settings_modal.is_none()
            && ctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::K))
        {
            self.active_tab = ActiveTab::Discover;
            self.close_active_details();
            ctx.memory_mut(|m| m.request_focus(search_id));
        }

        egui::Panel::top("cinevault_top_bar")
            .frame(
                egui::Frame::new()
                    .fill(theme::BG_BAR)
                    .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                    .inner_margin(Margin::symmetric(16, 10)),
            )
            .show(ui, |ui| {
                // Row 1: Brand, Tabs, Global Search, Actions
                ui.horizontal(|ui| {
                    // Brand
                    ui.label(
                        RichText::new("CineVault")
                            .size(20.0)
                            .strong()
                            .color(theme::TEXT_PRIMARY),
                    );
                    theme::draw_badge(ui, "NATIVE", theme::PRIMARY, Color32::WHITE);

                    ui.add_space(12.0);

                    // Primary navigation tabs
                    if theme::pill_button(ui, "Discover", self.active_tab == ActiveTab::Discover)
                        .clicked()
                    {
                        self.active_tab = ActiveTab::Discover;
                        self.close_active_details();
                        self.maybe_auto_top_up_discover(&ctx);
                    }
                    let lib_tab_label = format!("My Library ({})", self.library_total_count);
                    if theme::pill_button(
                        ui,
                        &lib_tab_label,
                        self.active_tab == ActiveTab::Library,
                    )
                    .clicked()
                    {
                        self.active_tab = ActiveTab::Library;
                        self.close_active_details();
                        self.autocomplete_visible = false;
                    }

                    ui.add_space(12.0);

                    // Reserve right-side action buttons width cleanly
                    let update_pill_label: Option<String> = match &self.update_status {
                        UpdateStatus::Available(info) => Some(format!("⬆ Update v{}", info.version)),
                        UpdateStatus::Downloading {
                            downloaded_bytes,
                            total_bytes,
                            ..
                        } => {
                            if *total_bytes > 0 {
                                let pct = ((*downloaded_bytes as f64 / *total_bytes as f64) * 100.0)
                                    .clamp(0.0, 100.0);
                                Some(format!("⬇ Updating {pct:.0}%"))
                            } else {
                                Some("⬇ Downloading...".to_string())
                            }
                        }
                        UpdateStatus::ReadyToInstall { .. } => {
                            Some("⬆ Restart to Update".to_string())
                        }
                        _ => None,
                    };
                    let right_controls_est = if update_pill_label.is_some() {
                        480.0
                    } else {
                        330.0
                    };
                    let search_w = (ui.available_width() - right_controls_est).clamp(160.0, 400.0);

                    let search_resp = ui.add(
                        egui::TextEdit::singleline(&mut self.search_input)
                            .id(search_id)
                            .desired_width(search_w)
                            .hint_text("Search movies, series, anime... (Ctrl+K)"),
                    );
                    search_box_rect = Some(search_resp.rect);
                    search_active = search_resp.has_focus() || search_resp.lost_focus();

                    if !self.search_input.is_empty() {
                        if ui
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
                                self.start_discover_or_search(&ctx, 1, false);
                            }
                        }
                    }

                    if search_resp.changed() {
                        self.active_tab = ActiveTab::Discover;
                        self.close_active_details();
                        if self.search_input.trim().len() < 2 {
                            self.autocomplete_items.clear();
                            self.autocomplete_visible = false;
                            self.autocomplete_selected = None;
                        }
                        self.debounce_deadline = Some(Instant::now() + Duration::from_millis(300));
                        ctx.request_repaint_after(Duration::from_millis(310));
                    }

                    // Keyboard handling while search or autocomplete is active
                    if search_resp.has_focus() || self.autocomplete_visible {
                        if self.autocomplete_visible && !self.autocomplete_items.is_empty() {
                            if ctx.input(|i| i.key_pressed(Key::ArrowDown)) {
                                let len = self.autocomplete_items.len();
                                self.autocomplete_selected = Some(match self.autocomplete_selected {
                                    Some(idx) => (idx + 1) % len,
                                    None => 0,
                                });
                            }
                            if ctx.input(|i| i.key_pressed(Key::ArrowUp)) {
                                let len = self.autocomplete_items.len();
                                self.autocomplete_selected = Some(match self.autocomplete_selected {
                                    Some(0) | None => len - 1,
                                    Some(idx) => idx - 1,
                                });
                            }
                            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                                self.autocomplete_visible = false;
                                self.autocomplete_selected = None;
                            }
                        }

                        if search_resp.lost_focus() && ctx.input(|i| i.key_pressed(Key::Enter)) {
                            if self.autocomplete_visible {
                                if let Some(idx) = self.autocomplete_selected {
                                    if let Some(item) = self.autocomplete_items.get(idx).cloned() {
                                        self.autocomplete_visible = false;
                                        self.autocomplete_selected = None;
                                        self.open_details(&ctx, item);
                                    }
                                } else {
                                    self.submit_search_immediately(&ctx);
                                }
                            } else {
                                self.submit_search_immediately(&ctx);
                            }
                        }
                    }

                    // Right controls: Export JSON, Import JSON, [Update Pill], Settings (<REGION>)
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let settings_label = format!("⚙ Settings ({})", self.config.region);
                        if ui.button(settings_label).clicked() {
                            self.autocomplete_visible = false;
                            self.open_settings_modal();
                        }
                        if let Some(pill_label) = update_pill_label {
                            let pill_btn = egui::Button::new(
                                RichText::new(pill_label)
                                    .size(12.5)
                                    .strong()
                                    .color(theme::TEXT_SUCCESS),
                            )
                            .fill(Color32::from_rgb(0x0D, 0x3B, 0x2E))
                            .stroke(Stroke::new(1.0, theme::TEXT_SUCCESS))
                            .corner_radius(CornerRadius::same(14));
                            if ui.add(pill_btn).clicked() {
                                self.autocomplete_visible = false;
                                self.open_settings_modal();
                            }
                        }
                        if ui.button("Import JSON").clicked() {
                            self.autocomplete_visible = false;
                            if let Some(ref mut details) = self.active_details {
                                details.close_trailer();
                            }
                            self.trigger_import_json(&ctx);
                        }
                        if ui.button("Export JSON").clicked() {
                            self.autocomplete_visible = false;
                            if let Some(ref mut details) = self.active_details {
                                details.close_trailer();
                            }
                            self.trigger_export_json();
                        }
                    });
                });

                ui.add_space(8.0);

                // Row 2: Category pills
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Category:")
                            .size(12.5)
                            .color(theme::TEXT_MUTED),
                    );
                    for cat in MediaCategory::ALL {
                        let selected = self.category == cat;
                        if theme::pill_button(ui, cat.label(), selected).clicked() {
                            self.category = cat;
                            self.active_tab = ActiveTab::Discover;
                            self.discover_page = 1;
                            self.discover_items.clear();
                            self.close_active_details();
                            self.autocomplete_visible = false;
                            self.start_discover_or_search(&ctx, 1, false);
                        }
                    }
                });

                // Row 3: Genre filter pills (Discover grid)
                if self.active_tab == ActiveTab::Discover && self.active_details.is_none() {
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new("Genre:")
                                .size(12.5)
                                .color(theme::TEXT_MUTED),
                        );
                        for genre in MediaGenre::ALL {
                            let selected = self.selected_genre == genre;
                            if theme::pill_button(ui, genre.label(), selected).clicked() {
                                self.selected_genre = genre;
                                self.active_tab = ActiveTab::Discover;
                                self.discover_page = 1;
                                self.discover_items.clear();
                                self.autocomplete_visible = false;
                                self.start_discover_or_search(&ctx, 1, false);
                            }
                        }
                    });
                }
            });

        (search_box_rect, search_active)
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
                    .fill(theme::BG_PANEL)
                    .stroke(Stroke::new(1.0, theme::PRIMARY))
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

    fn render_status_bar(&mut self, ui: &mut egui::Ui) {
        if let Some(ref toast) = self.toast {
            if Instant::now() >= toast.expires_at {
                self.toast = None;
            }
        }

        egui::Panel::bottom("cinevault_status_bar")
            .frame(
                egui::Frame::new()
                    .fill(theme::BG_BAR)
                    .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                    .inner_margin(Margin::symmetric(16, 6)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "DB: {} • Source: IMDb (Primary) • Region: {}",
                            self.config.db_filename(),
                            self.config.region
                        ))
                        .size(12.0)
                        .color(theme::TEXT_MUTED),
                    );

                    if let Some(ref toast) = self.toast {
                        ui.label(RichText::new("·").size(12.0).color(theme::TEXT_MUTED));
                        let color = if toast.is_error {
                            theme::TEXT_DANGER
                        } else {
                            theme::TEXT_SUCCESS
                        };
                        ui.label(RichText::new(&toast.message).size(12.0).color(color));
                    }
                });
            });
    }
}

impl eframe::App for CineVaultApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        if !self.initial_load_started {
            self.initial_load_started = true;
            self.start_imdb_ratings_sync_if_needed(&ctx);
            self.start_discover_or_search(&ctx, 1, false);
            self.start_update_check(&ctx, true);
        }

        self.drain_events(&ctx);
        self.process_debounce(&ctx);

        let is_trailer_fullscreen = self
            .active_details
            .as_ref()
            .is_some_and(|d| d.trailer_fullscreen);
        let (search_rect, search_active) = if is_trailer_fullscreen {
            (None, false)
        } else {
            let top = self.render_top_bar(ui);
            self.render_status_bar(ui);
            top
        };

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(if is_trailer_fullscreen {
                        Color32::BLACK
                    } else {
                        theme::BG_WINDOW
                    })
                    .inner_margin(if self.active_details.is_some() {
                        Margin::ZERO
                    } else {
                        Margin::same(18)
                    }),
            )
            .show(ui, |ui| {
                if let Some(mut details_state) = self.active_details.take() {
                    let source_tab_label = match self.active_tab {
                        ActiveTab::Discover => "Discover",
                        ActiveTab::Library => "My Library",
                    };
                    let allow_escape = self.settings_modal.is_none()
                        && !self.autocomplete_visible
                        && !search_active;
                    let allow_webview =
                        self.settings_modal.is_none() && !details_state.is_trailer_suppressed();
                    let webview_frame = if !allow_webview {
                        if details_state.is_trailer_suppressed() {
                            details_state.banner_video_enabled = false;
                        }
                        details_state.close_trailer();
                        None
                    } else {
                        Some(&*frame)
                    };
                    let details_action = render_details_view(
                        ui,
                        webview_frame,
                        &mut details_state,
                        source_tab_label,
                        &self.config.region,
                        allow_escape,
                        &mut self.image_cache,
                        &self.runtime,
                        &self.tx,
                    );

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
                                            details_state.date_added = saved.date_added;
                                            self.refresh_library();
                                            self.maybe_auto_top_up_discover(&ctx);
                                            self.set_toast(
                                                format!("Saved '{}' to My Library.", saved.title),
                                                false,
                                            );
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
                                            details_state.paused_at_seconds =
                                                saved.paused_at_seconds;
                                            details_state.timestamp_input =
                                                format_timestamp(saved.paused_at_seconds);
                                            details_state.date_added = saved.date_added;
                                            self.refresh_library();
                                            self.maybe_auto_top_up_discover(&ctx);
                                            self.set_toast(
                                                format!(
                                                    "Saved pause timestamp: {}",
                                                    format_timestamp(saved.paused_at_seconds)
                                                ),
                                                false,
                                            );
                                        }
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
                                    self.set_toast(
                                        format!("Opened {site_name} in browser"),
                                        false,
                                    );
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
                        }
                    }

                    if keep_open {
                        if details_state.trailer_fullscreen {
                            self.trailer_fullscreen_owned = true;
                        } else if self.trailer_fullscreen_owned {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                            self.trailer_fullscreen_owned = false;
                        }
                        self.active_details = Some(details_state);
                    } else {
                        if self.trailer_fullscreen_owned || details_state.trailer_fullscreen {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                            self.trailer_fullscreen_owned = false;
                        }
                        details_state.close_trailer();
                        self.details_exit_started = Some(Instant::now());
                        ctx.request_repaint();
                    }
                    return;
                }

                if self.trailer_fullscreen_owned {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                    self.trailer_fullscreen_owned = false;
                }

                match self.active_tab {
                    ActiveTab::Discover => {
                        let act = render_discover_view(
                            ui,
                            DiscoverViewState {
                                category: self.category,
                                selected_genre: self.selected_genre,
                                active_query: &self.active_search_query,
                                items: &self.discover_items,
                                page: self.discover_page,
                                total_pages: self.discover_total_pages,
                                is_loading: self.discover_loading,
                                is_loading_more: self.discover_loading_more,
                                error_message: self.discover_error.as_deref(),
                                library_statuses: &self.library_status_index,
                            },
                            &mut self.image_cache,
                            &self.runtime,
                            &self.tx,
                        );

                        if let Some(act) = act {
                            match act {
                                DiscoverUiAction::Refresh => {
                                    self.start_discover_or_search(&ctx, 1, false);
                                }
                                DiscoverUiAction::ClearGenre => {
                                    self.selected_genre = MediaGenre::All;
                                    self.discover_page = 1;
                                    self.discover_items.clear();
                                    self.start_discover_or_search(&ctx, 1, false);
                                }
                                DiscoverUiAction::LoadMore => {
                                    if !self.discover_loading_more
                                        && self.discover_page < self.discover_total_pages
                                    {
                                        let next_page = self.discover_page + 1;
                                        self.start_discover_or_search(&ctx, next_page, true);
                                    }
                                }
                                DiscoverUiAction::OpenSettings => {
                                    self.open_settings_modal();
                                }
                                DiscoverUiAction::SwitchToLibrary => {
                                    self.active_tab = ActiveTab::Library;
                                }
                                DiscoverUiAction::OpenDetails(item) => {
                                    self.open_details(&ctx, item);
                                }
                                DiscoverUiAction::SetStatus(item, status) => {
                                    if let Some(ref db) = self.db {
                                        match db.upsert_from_media_item(&item, status) {
                                            Ok(_) => {
                                                self.refresh_library();
                                                self.maybe_auto_top_up_discover(&ctx);
                                                self.set_toast(
                                                    format!(
                                                        "Saved '{}' as {}.",
                                                        item.title,
                                                        status.as_str()
                                                    ),
                                                    false,
                                                );
                                            }
                                            Err(e) => self.set_toast(e, true),
                                        }
                                    }
                                }
                            }
                        }
                    }
                    ActiveTab::Library => {
                        let act = render_library_view(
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
                        );

                        if let Some(act) = act {
                            match act {
                                LibraryUiAction::SelectStatusFilter(filter) => {
                                    self.library_status_filter = filter;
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
                                    self.open_details(&ctx, entry.to_media_item());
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
                                            Ok(_) => {
                                                self.refresh_library();
                                                self.set_toast(
                                                    format!("Updated status to {}.", status.as_str()),
                                                    false,
                                                );
                                            }
                                            Err(e) => self.set_toast(e, true),
                                        }
                                    }
                                }
                                LibraryUiAction::IncrementEpisode {
                                    imdb_id,
                                    tmdb_id,
                                    media_type,
                                } => {
                                    if let Some(ref db) = self.db {
                                        match db.increment_episode_by_identity(
                                            &imdb_id,
                                            tmdb_id,
                                            &media_type,
                                        ) {
                                            Ok(Some(updated)) => {
                                                self.refresh_library();
                                                self.set_toast(
                                                    format!(
                                                        "{} · Episode {}",
                                                        updated.title, updated.current_episode
                                                    ),
                                                    false,
                                                );
                                            }
                                            Ok(None) => {}
                                            Err(e) => self.set_toast(e, true),
                                        }
                                    }
                                }
                                LibraryUiAction::RemoveEntry {
                                    imdb_id,
                                    tmdb_id,
                                    media_type,
                                } => {
                                    if let Some(ref db) = self.db {
                                        match db.remove_entry_by_identity(
                                            &imdb_id,
                                            tmdb_id,
                                            &media_type,
                                        ) {
                                            Ok(_) => {
                                                self.refresh_library();
                                                self.set_toast("Removed title from library.", false);
                                            }
                                            Err(e) => self.set_toast(e, true),
                                        }
                                    }
                                }
                                LibraryUiAction::SwitchToDiscover => {
                                    self.active_tab = ActiveTab::Discover;
                                    self.maybe_auto_top_up_discover(&ctx);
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

                if let Some(started) = self.details_exit_started {
                    let exit_t = (Instant::now()
                        .saturating_duration_since(started)
                        .as_secs_f32()
                        / 0.15)
                        .clamp(0.0, 1.0);
                    if exit_t >= 1.0 {
                        self.details_exit_started = None;
                    } else {
                        let alpha = ((1.0 - theme::ease_out_cubic(exit_t)) * 220.0).round() as u8;
                        if alpha > 0 {
                            let scrim = Color32::from_rgba_unmultiplied(
                                theme::BG_WINDOW.r(),
                                theme::BG_WINDOW.g(),
                                theme::BG_WINDOW.b(),
                                alpha,
                            );
                            ui.painter().rect_filled(ui.clip_rect(), 0.0, scrim);
                        }
                        ctx.request_repaint();
                    }
                }
            });

        // Floating autocomplete popup over content
        self.render_autocomplete_popup(&ctx, search_rect);

        // Settings Modal
        if let Some(mut settings_state) = self.settings_modal.take() {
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
                            if let Err(err) =
                                updater::launch_installer_and_exit(info, local_path, &ctx)
                            {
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
                    } => {
                        let old_tmdb = self.config.tmdb_api_key.clone();
                        let old_omdb = self.config.omdb_api_key.clone();
                        let old_region = self.config.region.clone();
                        match self.config.save_settings(
                            &tmdb_api_key,
                            &omdb_api_key,
                            &region,
                            developer_mode,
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
    }
}
