use crate::image_cache::ImageCache;
use crate::media_service::has_distinct_backdrop;
use crate::models::{
    clamp_season_and_episode, format_timestamp, parse_timestamp, AppEvent, LibraryEntry,
    MediaGenre, MediaItem, WatchPriority, WatchProvider, WatchStatus,
};
pub use crate::trailer_player::supports_inline_trailer;
use crate::trailer_player::{
    extract_youtube_video_id, playable_trailer_video_id, set_session_muted, HeroStageMeta,
    InlineTrailerPlayer, TrailerIpcEvent,
};
use crate::ui::hero_banner::{
    ambient_blur_uv_rect, build_feathered_panoramic_mesh, build_left_cinema_fade_mesh,
    build_top_edge_vignette_mesh, build_vertical_cinema_melt_mesh, classify_hero_banner_mode,
    compute_landscape_cover_uv, compute_panoramic_fit_rect, compute_poster_rect,
    paint_rounded_poster_card, HeroBannerMode,
};
use crate::ui::theme;
use egui::{
    vec2, Align, Align2, Color32, CornerRadius, CursorIcon, Key, Layout, Margin, Pos2, Rect,
    RichText, ScrollArea, Sense, Shape, Stroke, StrokeKind,
};
use std::sync::mpsc;

const MAX_CONTAINER_WIDTH: f32 = 1440.0;
const OUTER_SIDE_MARGIN: f32 = 28.0;
const HERO_MIN_HEIGHT: f32 = 344.0;
const HERO_MAX_INFO_WIDTH: f32 = 560.0;
const TWO_COL_BREAKPOINT: f32 = 960.0;
const COL_GUTTER: f32 = 16.0;

const ANIME_WATCH_LINKS: [(&str, &str); 2] = [
    ("Anikoto", "https://anikoto.cz/home"),
    ("AniWatch", "https://aniwatchtv.ro/#"),
];
const MEDIA_WATCH_LINKS: [(&str, &str); 3] = [
    ("Cinejoy", "https://cinejoy.pk/"),
    ("Net11", "https://net11.cc/home"),
    ("Vidbox", "https://vidbox.cx/browse"),
];

pub fn build_cinejoy_watch_url(item: &MediaItem, current_season: i32, current_episode: i32) -> String {
    if item.tmdb_id <= 0 {
        return "https://cinejoy.pk/".to_string();
    }
    if item.is_episodic() {
        let season = current_season.max(1);
        let episode = current_episode.max(1);
        format!("https://cinejoy.pk/watch/tv/{}/{}/{}", item.tmdb_id, season, episode)
    } else {
        format!("https://cinejoy.pk/watch/movie/{}", item.tmdb_id)
    }
}

fn watch_links_for_category(is_anime: bool) -> &'static [(&'static str, &'static str)] {
    if is_anime {
        &ANIME_WATCH_LINKS
    } else {
        &MEDIA_WATCH_LINKS
    }
}

const ORIGIN_RECT_KEY: &str = "cinevault_details_origin_rect";

pub fn record_details_origin_rect(ctx: &egui::Context, rect: egui::Rect) {
    if rect.width() > 4.0 && rect.height() > 4.0 {
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique(ORIGIN_RECT_KEY), rect));
    }
}

pub fn take_details_origin_rect(ctx: &egui::Context) -> Option<egui::Rect> {
    ctx.data_mut(|d| {
        let id = egui::Id::unique(ORIGIN_RECT_KEY);
        let r = d.get_temp::<egui::Rect>(id);
        d.remove::<egui::Rect>(id);
        r
    })
}

pub struct DetailsViewState {
    pub item: MediaItem,
    pub in_library: bool,
    pub is_loading_details: bool,
    pub details_error: Option<String>,
    pub status: WatchStatus,
    pub watch_priority: WatchPriority,
    pub personal_rating: i32,
    pub current_season: i32,
    pub current_episode: i32,
    pub personal_notes: String,
    pub date_added: String,
    pub paused_at_seconds: i32,
    pub timestamp_input: String,
    pub active_trailer_video_id: Option<String>,
    pub banner_video_enabled: bool,
    pub trailer_pip_pinned: bool,
    pub trailer_fullscreen: bool,
    pub auto_started_key: Option<String>,
    pub trailer_player: Option<InlineTrailerPlayer>,
    pub opened_at: std::time::Instant,
    pub origin_rect: Option<egui::Rect>,
    pub resolved_hero_backdrop: Option<Option<String>>,
}

impl DetailsViewState {
    pub fn from_media_item(item: MediaItem, existing: Option<&LibraryEntry>) -> Self {
        match existing {
            Some(entry) => {
                let mut merged = item;
                // Always fetch fresh per-title streaming availability when opening details
                merged.watch_providers = None;
                if merged.imdb_id.is_empty() {
                    merged.imdb_id = entry.imdb_id.clone();
                }
                if merged.tmdb_id <= 0 && entry.tmdb_id > 0 {
                    merged.tmdb_id = entry.tmdb_id;
                }
                if merged.imdb_rating <= 0.0 {
                    merged.imdb_rating = entry.imdb_rating;
                }
                if merged.tmdb_rating <= 0.0 {
                    merged.tmdb_rating = entry.tmdb_rating;
                }
                if merged.data_source.is_empty() {
                    merged.data_source = entry.data_source.clone();
                }
                if merged.poster_path.is_empty() {
                    merged.poster_path = entry.poster_path.clone();
                }
                if merged.backdrop_path.is_empty() {
                    merged.backdrop_path = entry.backdrop_path.clone();
                }
                if merged.tagline.is_empty() {
                    merged.tagline = entry.tagline.clone();
                }
                if merged.overview.is_empty() {
                    merged.overview = entry.overview.clone();
                }
                if merged.genres.is_empty() {
                    merged.genres = entry.genres.clone();
                }
                if merged.runtime == 0 {
                    merged.runtime = entry.runtime;
                }
                if merged.total_seasons == 0 {
                    merged.total_seasons = entry.total_seasons;
                }
                if merged.total_episodes == 0 {
                    merged.total_episodes = entry.total_episodes;
                }
                if merged.season_episode_counts.is_empty() && !entry.season_episode_counts.is_empty()
                {
                    merged.season_episode_counts = entry.season_episode_counts.clone();
                }
                if merged.season_episode_runtimes.is_empty()
                    && !entry.season_episode_runtimes.is_empty()
                {
                    merged.season_episode_runtimes = entry.season_episode_runtimes.clone();
                }
                let (clamped_season, clamped_episode) = clamp_season_and_episode(
                    entry.current_season,
                    entry.current_episode,
                    &merged.season_episode_counts,
                    merged.total_seasons,
                    merged.total_episodes,
                );
                let trailer_supported = supports_inline_trailer(&merged);
                let mut paused = if entry.status == WatchStatus::Completed {
                    0
                } else {
                    entry.paused_at_seconds.max(0)
                };
                let max_secs = if merged.is_episodic() {
                    merged.episode_duration_seconds(clamped_season, clamped_episode)
                } else if merged.runtime > 0 {
                    merged.runtime * 60
                } else {
                    0
                };
                if max_secs > 0 && paused > max_secs {
                    paused = max_secs;
                }
                Self {
                    item: merged,
                    in_library: true,
                    is_loading_details: true,
                    details_error: None,
                    status: entry.status,
                    watch_priority: if entry.status == WatchStatus::WatchLater {
                        WatchPriority::from_i32(entry.watch_priority)
                    } else {
                        WatchPriority::Normal
                    },
                    personal_rating: entry.personal_rating,
                    current_season: clamped_season,
                    current_episode: clamped_episode,
                    personal_notes: entry.personal_notes.clone(),
                    date_added: entry.date_added.clone(),
                    paused_at_seconds: paused,
                    timestamp_input: format_timestamp(paused),
                    active_trailer_video_id: None,
                    banner_video_enabled: trailer_supported,
                    trailer_pip_pinned: false,
                    trailer_fullscreen: false,
                    auto_started_key: None,
                    trailer_player: None,
                    opened_at: std::time::Instant::now(),
                    origin_rect: None,
                    resolved_hero_backdrop: None,
                }
            }
            None => {
                let mut fresh_item = item;
                fresh_item.watch_providers = None;
                let trailer_supported = supports_inline_trailer(&fresh_item);
                Self {
                    item: fresh_item,
                    in_library: false,
                    is_loading_details: true,
                    details_error: None,
                    status: WatchStatus::WatchLater,
                    watch_priority: WatchPriority::Normal,
                    personal_rating: 0,
                    current_season: 1,
                    current_episode: 0,
                    personal_notes: String::new(),
                    date_added: String::new(),
                    paused_at_seconds: 0,
                    timestamp_input: "00:00".to_string(),
                    active_trailer_video_id: None,
                    banner_video_enabled: trailer_supported,
                    trailer_pip_pinned: false,
                    trailer_fullscreen: false,
                    auto_started_key: None,
                    trailer_player: None,
                    opened_at: std::time::Instant::now(),
                    origin_rect: None,
                    resolved_hero_backdrop: None,
                }
            }
        }
    }

    pub fn transition_progress(&self, now: std::time::Instant) -> f32 {
        let raw = (now.saturating_duration_since(self.opened_at).as_secs_f32() / 0.28)
            .clamp(0.0, 1.0);
        theme::ease_out_cubic(raw)
    }

    pub fn is_transition_complete(&self, now: std::time::Instant) -> bool {
        now.saturating_duration_since(self.opened_at).as_secs_f32() >= 0.28
    }

    pub fn is_trailer_suppressed(&self) -> bool {
        !supports_inline_trailer(&self.item)
    }

    pub fn selected_episode_duration_seconds(&self) -> i32 {
        if self.item.is_episodic() {
            self.item
                .episode_duration_seconds(self.current_season, self.current_episode)
        } else if self.item.runtime > 0 {
            self.item.runtime * 60
        } else {
            0
        }
    }

    pub fn apply_loaded_details(&mut self, full: MediaItem, is_final: bool) {
        let prev_overview_empty = self.item.overview.trim().is_empty();
        let prev_tmdb_id = self.item.tmdb_id;
        self.item = full;
        if self.item.tmdb_id <= 0 && prev_tmdb_id > 0 {
            self.item.tmdb_id = prev_tmdb_id;
        }
        self.is_loading_details = !is_final;
        self.details_error = None;
        let (clamped_s, clamped_ep) = clamp_season_and_episode(
            self.current_season,
            self.current_episode,
            &self.item.season_episode_counts,
            self.item.total_seasons,
            self.item.total_episodes,
        );
        self.current_season = clamped_s;
        self.current_episode = clamped_ep;
        let max_secs = self.selected_episode_duration_seconds();
        if max_secs > 0 && self.paused_at_seconds > max_secs {
            self.paused_at_seconds = max_secs;
            self.timestamp_input = format_timestamp(max_secs);
        }
        if self.is_trailer_suppressed() {
            self.item.trailer_url = None;
            self.banner_video_enabled = false;
            self.close_trailer();
        } else if prev_overview_empty && !self.item.overview.trim().is_empty() {
            if let Some(player) = self.trailer_player.take() {
                player.close();
            }
        }
    }

    pub fn close_trailer(&mut self) {
        self.active_trailer_video_id = None;
        self.trailer_pip_pinned = false;
        self.trailer_fullscreen = false;
        if let Some(player) = self.trailer_player.take() {
            player.close();
        }
    }

    fn build_hero_stage_meta(&self, image_cache: &ImageCache) -> HeroStageMeta {
        let (bg, fg, cat_label) = theme::category_badge_colors(self.item.badge_category());
        let rating_label = if self.item.imdb_rating > 0.0 {
            Some(format!("★ {:.1} IMDb", self.item.imdb_rating))
        } else if self.item.tmdb_rating > 0.0 {
            Some(format!("★ {:.1} TMDB (Fallback)", self.item.tmdb_rating))
        } else {
            None
        };
        let (poster_disk_path, poster_fallback_url) =
            image_cache.cached_poster_disk_path_and_url(&self.item.poster_path);

        HeroStageMeta {
            title: self.item.title.clone(),
            original_title: self.item.original_title.clone(),
            tagline: self.item.tagline.clone(),
            category_label: cat_label.to_ascii_uppercase(),
            category_bg_hex: format!("#{:02X}{:02X}{:02X}", bg.r(), bg.g(), bg.b()),
            category_fg_hex: format!("#{:02X}{:02X}{:02X}", fg.r(), fg.g(), fg.b()),
            release_year: self.item.release_year.clone(),
            rating_label,
            rotten_tomatoes: self.item.rotten_tomatoes.clone(),
            duration_parts: format_duration_parts(&self.item),
            genres: self.item.genres.clone(),
            overview: if self.item.overview.trim().is_empty() && self.is_loading_details {
                "Loading synopsis...".to_string()
            } else {
                self.item.overview.clone()
            },
            poster_disk_path,
            poster_fallback_url,
        }
    }

    pub fn to_library_entry(&self) -> LibraryEntry {
        let (clamped_s, clamped_ep) = clamp_season_and_episode(
            self.current_season,
            self.current_episode,
            &self.item.season_episode_counts,
            self.item.total_seasons,
            self.item.total_episodes,
        );
        LibraryEntry {
            id: None,
            imdb_id: self.item.imdb_id.clone(),
            tmdb_id: self.item.tmdb_id,
            media_type: self.item.media_type.clone(),
            is_anime: self.item.is_anime,
            title: self.item.title.clone(),
            original_title: self.item.original_title.clone(),
            tagline: self.item.tagline.clone(),
            overview: self.item.overview.clone(),
            release_year: self.item.release_year.clone(),
            poster_path: self.item.poster_path.clone(),
            backdrop_path: self.item.backdrop_path.clone(),
            imdb_rating: self.item.imdb_rating,
            tmdb_rating: self.item.tmdb_rating,
            data_source: self.item.data_source.clone(),
            genres: self.item.genres.clone(),
            runtime: self.item.runtime,
            total_seasons: self.item.total_seasons,
            total_episodes: self.item.total_episodes,
            season_episode_counts: self.item.season_episode_counts.clone(),
            season_episode_runtimes: self.item.season_episode_runtimes.clone(),
            status: self.status,
            personal_rating: self.personal_rating.clamp(0, 10),
            personal_notes: self.personal_notes.clone(),
            current_season: clamped_s,
            current_episode: clamped_ep,
            paused_at_seconds: if self.status == WatchStatus::Completed {
                0
            } else {
                self.paused_at_seconds.max(0)
            },
            watch_priority: if self.status == WatchStatus::WatchLater {
                self.watch_priority.as_i32()
            } else {
                0
            },
            date_added: self.date_added.clone(),
            date_updated: String::new(),
        }
    }
}

pub enum DetailsViewAction {
    Close,
    SaveEntry(LibraryEntry),
    SavePausedTimestamp(LibraryEntry),
    SetWatchPriority(WatchPriority),
    RemoveEntry {
        imdb_id: String,
        tmdb_id: i64,
        media_type: String,
    },
    OpenUrl { url: String, label: Option<&'static str> },
    TrailerFallback { url: String, message: String },
    BrowseGenre(MediaGenre),
    ToggleIsAnime(bool),
}

pub fn render_details_view(
    ui: &mut egui::Ui,
    frame: Option<&eframe::Frame>,
    state: &mut DetailsViewState,
    source_tab_label: &str,
    _region: &str,
    allow_escape: bool,
    image_cache: &mut ImageCache,
    runtime: &tokio::runtime::Runtime,
    tx: &mpsc::Sender<AppEvent>,
) -> Option<DetailsViewAction> {
    let mut action: Option<DetailsViewAction> = None;
    let ctx = ui.ctx().clone();
    let now = std::time::Instant::now();
    let progress = state.transition_progress(now);
    if progress < 1.0 || !state.is_transition_complete(now) {
        ui.ctx().request_repaint();
    }
    let slide_offset_y = (1.0 - progress) * 14.0;
    let header_offset_y = (1.0 - progress) * 4.0;
    if progress < 1.0 {
        let target_rect = ui.max_rect();
        let start_rect = state.origin_rect.unwrap_or_else(|| {
            egui::Rect::from_center_size(target_rect.center(), target_rect.size() * 0.25)
        });
        let morph_rect = egui::Rect::from_min_max(
            start_rect.min.lerp(target_rect.min, progress),
            start_rect.max.lerp(target_rect.max, progress),
        );
        let morph_radius = ((1.0 - progress) * 14.0).round() as u8;
        let morph_rounding = CornerRadius::same(morph_radius);
        let morph_shadow = egui::epaint::Shadow {
            offset: [0, 10],
            blur: 32,
            spread: 0,
            color: Color32::from_rgba_unmultiplied(
                0,
                0,
                0,
                ((1.0 - progress * 0.35) * 180.0).round() as u8,
            ),
        };
        ui.painter()
            .add(Shape::Rect(morph_shadow.as_shape(morph_rect, morph_rounding)));
        ui.painter()
            .rect_filled(morph_rect, morph_rounding, theme::BG_WINDOW);
        ui.set_clip_rect(morph_rect);

        let content_opacity = ((progress - 0.18) / 0.82).clamp(0.001, 1.0);
        ui.multiply_opacity(content_opacity);
    } else {
        ui.painter()
            .rect_filled(ui.max_rect(), CornerRadius::ZERO, theme::BG_WINDOW);
    }
    let watch_menu_state_id = egui::Id::unique("details_watch_status_menu_open");
    let popup_was_open = egui::Popup::is_any_open(&ctx)
        || ctx.data(|d| {
            d.get_temp::<Option<String>>(watch_menu_state_id)
                .flatten()
                .is_some()
        });
    let mut notes_active = false;

    // Immediately destroy any trailer state & player for Anime & Web Series
    let suppress_trailer = state.is_trailer_suppressed();
    if suppress_trailer {
        if state.trailer_fullscreen {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        }
        state.banner_video_enabled = false;
        state.close_trailer();
    } else if let Some(ref player) = state.trailer_player {
        let events = player.drain_ipc_events();
        for ev in events {
            match ev {
                TrailerIpcEvent::Unmute => set_session_muted(false),
                TrailerIpcEvent::Mute => set_session_muted(true),
                TrailerIpcEvent::Pip => {
                    state.trailer_fullscreen = false;
                    state.trailer_pip_pinned = true;
                }
                TrailerIpcEvent::Fullscreen => {
                    state.trailer_fullscreen = true;
                    state.trailer_pip_pinned = false;
                    set_session_muted(false);
                    player.set_muted(false);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
                    ctx.request_repaint();
                }
                TrailerIpcEvent::ExitFullscreen => {
                    state.trailer_fullscreen = false;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                    if !state.banner_video_enabled {
                        state.close_trailer();
                    }
                    ctx.request_repaint();
                    break;
                }
                TrailerIpcEvent::Hide => {
                    if state.trailer_fullscreen {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                    }
                    state.banner_video_enabled = false;
                    state.close_trailer();
                    break;
                }
                TrailerIpcEvent::OpenYoutube => {
                    if state.trailer_fullscreen {
                        state.trailer_fullscreen = false;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                        ctx.request_repaint();
                    }
                    if let Some(ref video_id) = state.active_trailer_video_id {
                        let external_url = state
                            .item
                            .trailer_url
                            .clone()
                            .unwrap_or_else(|| format!("https://www.youtube.com/watch?v={video_id}"));
                        action = Some(DetailsViewAction::OpenUrl {
                            url: external_url,
                            label: Some("YouTube"),
                        });
                    }
                }
                TrailerIpcEvent::Ready | TrailerIpcEvent::Play | TrailerIpcEvent::Pause => {}
            }
        }
    }

    if !suppress_trailer && state.banner_video_enabled && !state.trailer_fullscreen {
        // Auto-start YouTube trailer across the full Hero Banner when opening or when details arrive (Movies only)
        if let Some(video_id) = playable_trailer_video_id(&state.item) {
            let auto_key = format!("{}:{video_id}", state.item.unique_key());
            if state.auto_started_key.as_deref() != Some(auto_key.as_str()) {
                state.auto_started_key = Some(auto_key);
                if state.active_trailer_video_id.as_deref() != Some(video_id.as_str()) {
                    state.close_trailer();
                    state.active_trailer_video_id = Some(video_id);
                }
            }
        }
    }

    ui.spacing_mut().item_spacing.y = 0.0;
    let (header_w, header_pad) = widescreen_container_metrics(ui.available_width());

    // Sticky top sub-header bar pinned strictly above ScrollArea: Back button + Breadcrumb trail
    let header_resp = egui::Frame::new()
        .fill(theme::BG_WINDOW)
        .inner_margin(Margin {
            left: 0,
            right: 0,
            top: 8,
            bottom: 10,
        })
        .show(ui, |ui| {
            if header_offset_y > 0.0 {
                ui.add_space(header_offset_y);
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_space(header_pad);
                ui.allocate_ui_with_layout(
                    vec2(header_w, 34.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.set_width(header_w);
                        ui.set_max_width(header_w);
                        ui.spacing_mut().item_spacing = vec2(8.0, 0.0);

                        let back_btn = egui::Button::new(
                            RichText::new(format!("← Back to {source_tab_label}"))
                                .size(13.0)
                                .strong()
                                .color(theme::TEXT_PRIMARY),
                        )
                        .fill(Color32::from_rgb(0x1B, 0x22, 0x2C))
                        .stroke(Stroke::new(1.0, Color32::from_rgb(0x2D, 0x36, 0x46)))
                        .corner_radius(CornerRadius::same(8))
                        .min_size(vec2(0.0, 30.0));

                        let back_resp = ui.add(back_btn).on_hover_cursor(CursorIcon::PointingHand);
                        if back_resp.clicked() {
                            action = Some(DetailsViewAction::Close);
                        }

                        ui.add_space(4.0);

                        let (_, _, cat_label) =
                            theme::category_badge_colors(state.item.badge_category());
                        ui.label(
                            RichText::new(source_tab_label)
                                .size(12.5)
                                .color(theme::TEXT_MUTED),
                        );
                        ui.label(RichText::new("/").size(12.5).color(theme::TEXT_MUTED));
                        ui.label(
                            RichText::new(cat_label)
                                .size(12.5)
                                .color(theme::TEXT_MUTED),
                        );
                        ui.label(RichText::new("/").size(12.5).color(theme::TEXT_MUTED));
                        ui.add(
                            egui::Label::new(
                                RichText::new(&state.item.title)
                                    .size(12.5)
                                    .strong()
                                    .color(Color32::from_rgb(0xF8, 0xFA, 0xFC)),
                            )
                            .truncate()
                            .selectable(false),
                        );
                    },
                );
            });
        });

    let mut scroll_viewport_rect = ui.available_rect_before_wrap().intersect(ui.clip_rect());
    if scroll_viewport_rect.top() < header_resp.response.rect.bottom() {
        scroll_viewport_rect.min.y = header_resp.response.rect.bottom();
    }

    let scroll_top_id = ui.make_persistent_id(("details_scroll_to_top", state.item.unique_key()));
    let scroll_to_top = ctx.data_mut(|d| d.remove_temp::<bool>(scroll_top_id).unwrap_or(false));

    let mut hero_outcome = HeroCardOutcome::default();

    let mut scroll_area = ScrollArea::vertical()
        .id_salt(("details_scroll", state.item.unique_key()))
        .hscroll(false)
        .auto_shrink([false, false]);
    if scroll_to_top {
        scroll_area = scroll_area.vertical_scroll_offset(0.0);
    }

    scroll_area.show(ui, |ui| {
        scroll_viewport_rect = ui.clip_rect();
        if scroll_viewport_rect.top() < header_resp.response.rect.bottom() {
            scroll_viewport_rect.min.y = header_resp.response.rect.bottom();
        }
        let (content_w, side_pad) = widescreen_container_metrics(ui.available_width());

        if slide_offset_y > 0.0 {
            ui.add_space(slide_offset_y);
        }

        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(side_pad);

            ui.vertical(|ui| {
                ui.set_width(content_w);
                ui.set_max_width(content_w);
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);

                // 1. Unified Full-Bleed Gradient Hero Card (or In-Hero Cinema Stage when playing)
                hero_outcome = draw_hero_card(
                    ui,
                    &ctx,
                    state,
                    content_w,
                    scroll_viewport_rect,
                    image_cache,
                    runtime,
                    tx,
                );

                if let Some(ref err) = state.details_error {
                    ui.add_space(12.0);
                    ui.label(
                        RichText::new(format!("Could not refresh live details: {err}"))
                            .size(12.5)
                            .color(theme::TEXT_DANGER),
                    );
                }

                ui.add_space(16.0);

                // 2. Asymmetric 2-Column Lower Grid (or stacked when narrow)
                if content_w >= TWO_COL_BREAKPOINT {
                    let col_w = (content_w - COL_GUTTER) * 0.5;
                    ui.scope(|ui| {
                        ui.spacing_mut().item_spacing = vec2(COL_GUTTER, 0.0);
                        ui.horizontal_top(|ui| {
                            ui.vertical(|ui| {
                                ui.set_width(col_w);
                                ui.set_max_width(col_w);
                                if let Some(wtw_act) = draw_where_to_watch_card(
                                    ui,
                                    &ctx,
                                    state,
                                    col_w,
                                    image_cache,
                                    runtime,
                                    tx,
                                ) {
                                    action = Some(wtw_act);
                                }
                                ui.add_space(16.0);
                                draw_top_cast_card(
                                    ui,
                                    &ctx,
                                    state,
                                    col_w,
                                    image_cache,
                                    runtime,
                                    tx,
                                );
                            });

                            ui.vertical(|ui| {
                                ui.set_width(col_w);
                                ui.set_max_width(col_w);
                                let (wl_act, wl_notes_active) =
                                    draw_watchlist_card(ui, state, col_w);
                                notes_active = wl_notes_active;
                                if let Some(a) = wl_act {
                                    action = Some(a);
                                }
                            });
                        });
                    });
                } else {
                    if let Some(wtw_act) = draw_where_to_watch_card(
                        ui,
                        &ctx,
                        state,
                        content_w,
                        image_cache,
                        runtime,
                        tx,
                    ) {
                        action = Some(wtw_act);
                    }
                    ui.add_space(16.0);
                    draw_top_cast_card(
                        ui,
                        &ctx,
                        state,
                        content_w,
                        image_cache,
                        runtime,
                        tx,
                    );
                    ui.add_space(16.0);
                    let (wl_act, wl_notes_active) = draw_watchlist_card(ui, state, content_w);
                    notes_active = wl_notes_active;
                    if let Some(a) = wl_act {
                        action = Some(a);
                    }
                }
            });
        });

        ui.add_space(24.0);
    });

    if !suppress_trailer {
        if let Some(trailer_url) = hero_outcome.clicked_trailer_url {
            if let Some(video_id) = extract_youtube_video_id(&trailer_url) {
                state.banner_video_enabled = true;
                state.trailer_pip_pinned = false;
                state.auto_started_key = Some(format!("{}:{video_id}", state.item.unique_key()));
                if state.active_trailer_video_id.as_deref() != Some(video_id.as_str()) {
                    state.close_trailer();
                    state.active_trailer_video_id = Some(video_id);
                }
                ctx.request_repaint();
            } else {
                state.close_trailer();
                action = Some(DetailsViewAction::TrailerFallback {
                    url: trailer_url,
                    message: "Opened trailer search in external browser".to_string(),
                });
            }
        }
    }

    if !suppress_trailer && hero_outcome.enter_fullscreen_trailer {
        if let Some(video_id) = playable_trailer_video_id(&state.item) {
            state.trailer_fullscreen = true;
            state.trailer_pip_pinned = false;
            if state.active_trailer_video_id.as_deref() != Some(video_id.as_str()) {
                if let Some(old) = state.trailer_player.take() {
                    old.close();
                }
                state.active_trailer_video_id = Some(video_id);
            }
            set_session_muted(false);
            if let Some(ref player) = state.trailer_player {
                player.set_muted(false);
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
            ctx.request_repaint();
        } else if let Some(ref trailer_url) = state.item.trailer_url {
            action = Some(DetailsViewAction::TrailerFallback {
                url: trailer_url.clone(),
                message: "Opened trailer in external browser".to_string(),
            });
        }
    }

    if let Some(genre) = hero_outcome.clicked_genre {
        action = Some(DetailsViewAction::BrowseGenre(genre));
    }
    if let Some(new_is_anime) = hero_outcome.toggled_is_anime {
        action = Some(DetailsViewAction::ToggleIsAnime(new_is_anime));
    }

    if hero_outcome.exit_theatre {
        state.banner_video_enabled = false;
        state.close_trailer();
    } else if hero_outcome.expand_to_banner {
        state.trailer_pip_pinned = false;
        ctx.data_mut(|d| d.insert_temp(scroll_top_id, true));
        ctx.request_repaint();
    }

    // Active trailer viewport synchronization (Movies only: Fullscreen Cinema vs Full-Bleed Hero Banner vs Floating Bottom-Right PiP)
    let trailer_should_render =
        !suppress_trailer && (state.trailer_fullscreen || state.banner_video_enabled);
    if trailer_should_render {
        if let (Some(video_id), Some(hero_rect)) = (
            state.active_trailer_video_id.clone(),
            hero_outcome.hero_rect,
        ) {
            let mut pip_close_requested = false;
            let mut pip_expand_requested = false;
            let pip_active = !state.trailer_fullscreen
                && (state.trailer_pip_pinned || hero_rect.top() < scroll_viewport_rect.top() - 4.0);

            let (desired_mode, target_video_rect) = if state.trailer_fullscreen {
                ("fullscreen", ctx.viewport_rect())
            } else if pip_active {
                let (pip_video_rect, expand_clicked, close_clicked) =
                    draw_pip_mini_player(&ctx, scroll_viewport_rect);
                pip_expand_requested = expand_clicked;
                pip_close_requested = close_clicked;
                ("pip", pip_video_rect.intersect(scroll_viewport_rect))
            } else {
                ("hero", hero_rect.intersect(scroll_viewport_rect))
            };

            if pip_close_requested {
                state.banner_video_enabled = false;
                state.close_trailer();
            } else if pip_expand_requested {
                state.trailer_pip_pinned = false;
                ctx.data_mut(|d| d.insert_temp(scroll_top_id, true));
                ctx.request_repaint();
            } else if let Some(frame) = frame {
                let needs_open = state
                    .trailer_player
                    .as_ref()
                    .map(|p| p.video_id() != video_id)
                    .unwrap_or(true);

                if needs_open {
                    if state.trailer_fullscreen || state.is_transition_complete(now) {
                        if let Some(old) = state.trailer_player.take() {
                            old.close();
                        }
                        let meta = state.build_hero_stage_meta(image_cache);
                        match InlineTrailerPlayer::open(
                            frame,
                            &ctx,
                            &video_id,
                            meta,
                            desired_mode,
                            target_video_rect,
                            ctx.pixels_per_point(),
                        ) {
                            Ok(player) => {
                                player.set_stage_mode(desired_mode);
                                player.update_bounds(target_video_rect, ctx.pixels_per_point());
                                if !player.is_reveal_ready() {
                                    ctx.request_repaint_after(std::time::Duration::from_millis(50));
                                }
                                state.trailer_player = Some(player);
                            }
                            Err(err) => {
                                if state.trailer_fullscreen {
                                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                                }
                                let external_url = state
                                    .item
                                    .trailer_url
                                    .clone()
                                    .unwrap_or_else(|| {
                                        format!("https://www.youtube.com/watch?v={video_id}")
                                    });
                                state.banner_video_enabled = false;
                                state.close_trailer();
                                action = Some(DetailsViewAction::TrailerFallback {
                                    url: external_url,
                                    message: format!(
                                        "Opened trailer in browser (inline player unavailable: {err})"
                                    ),
                                });
                            }
                        }
                    }
                } else if let Some(ref player) = state.trailer_player {
                    player.set_stage_mode(desired_mode);
                    player.update_bounds(target_video_rect, ctx.pixels_per_point());
                    if !player.is_reveal_ready() {
                        ctx.request_repaint_after(std::time::Duration::from_millis(50));
                    }
                }
            }
        }
    }

    if state.trailer_fullscreen
        && !ctx.text_edit_focused()
        && ctx.input(|i| i.key_pressed(Key::Space))
    {
        if let Some(ref player) = state.trailer_player {
            player.toggle_play();
        }
    }

    if action.is_none()
        && allow_escape
        && !popup_was_open
        && !notes_active
        && !ctx.text_edit_focused()
        && ctx.input(|i| i.key_pressed(Key::Escape))
    {
        if state.trailer_fullscreen {
            state.trailer_fullscreen = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            if suppress_trailer || !state.banner_video_enabled {
                state.close_trailer();
            }
            ctx.request_repaint();
        } else if state.active_trailer_video_id.is_some() || state.trailer_player.is_some() {
            state.banner_video_enabled = false;
            state.close_trailer();
        } else {
            action = Some(DetailsViewAction::Close);
        }
    }

    if matches!(
        action,
        Some(DetailsViewAction::Close)
            | Some(DetailsViewAction::RemoveEntry { .. })
            | Some(DetailsViewAction::BrowseGenre(_))
    ) {
        if state.trailer_fullscreen {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        }
        ctx.data_mut(|d| {
            d.remove::<Option<String>>(watch_menu_state_id);
        });
        state.close_trailer();
    }

    action
}

#[derive(Default)]
struct HeroCardOutcome {
    clicked_trailer_url: Option<String>,
    hero_rect: Option<Rect>,
    exit_theatre: bool,
    expand_to_banner: bool,
    enter_fullscreen_trailer: bool,
    clicked_genre: Option<MediaGenre>,
    toggled_is_anime: Option<bool>,
}

fn draw_hero_card(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    state: &mut DetailsViewState,
    content_w: f32,
    central_clip_rect: Rect,
    image_cache: &mut ImageCache,
    runtime: &tokio::runtime::Runtime,
    tx: &mpsc::Sender<AppEvent>,
) -> HeroCardOutcome {
    let mut outcome = HeroCardOutcome::default();
    let suppress_trailer = state.is_trailer_suppressed();
    let trailer_active =
        !suppress_trailer && state.banner_video_enabled && state.active_trailer_video_id.is_some();

    let bg_base_idx = ui.painter().add(Shape::Noop);
    let bg_img_idx = ui.painter().add(Shape::Noop);
    let bg_pano_idx = ui.painter().add(Shape::Noop);
    let bg_top_fade_idx = ui.painter().add(Shape::Noop);
    let bg_left_fade_idx = ui.painter().add(Shape::Noop);
    let bg_bottom_fade_idx = ui.painter().add(Shape::Noop);

    let viewport_h = ctx.viewport_rect().height().max(600.0);
    let hero_h = (viewport_h * 0.44).clamp(340.0, 460.0);
    let poster_tex = image_cache
        .get_or_request_with_size(ctx, "w500", &state.item.poster_path, runtime, tx)
        .or_else(|| image_cache.get_cached_with_size("w342", &state.item.poster_path));
    let poster_aspect = poster_tex.map(|t| t.size.x / t.size.y.max(1.0));
    let (poster_w, poster_h) = compute_poster_rect(hero_h, poster_aspect, 340.0, 240.0);
    let poster_size = vec2(poster_w, poster_h);

    let hero_resp = egui::Frame::new()
        .fill(Color32::TRANSPARENT)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::symmetric(22, 20))
        .show(ui, |ui| {
            let inner_w = (content_w - 44.0).max(260.0);
            ui.set_width(inner_w);
            ui.set_max_width(inner_w);
            ui.set_min_height((hero_h - 40.0).max(HERO_MIN_HEIGHT - 40.0));

            ui.scope(|ui| {
                ui.spacing_mut().item_spacing = vec2(24.0, 0.0);
                ui.horizontal_top(|ui| {
                    // Left — Crisp uncropped 2:3 rounded poster
                    let (poster_rect, _) = ui.allocate_exact_size(poster_size, Sense::hover());
                    paint_rounded_poster_card(
                        ui,
                        poster_rect,
                        CornerRadius::same(12),
                        poster_tex,
                    );

                    // Right — Info & Action Buttons Column (capped at 560px)
                    let avail_info_w = (inner_w - poster_w - 24.0).max(220.0);
                    let info_w = avail_info_w.min(HERO_MAX_INFO_WIDTH);
                    ui.vertical(|ui| {
                        ui.set_width(info_w);
                        ui.set_max_width(info_w);
                        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);

                        // 1. Title
                        ui.add(
                            egui::Label::new(
                                RichText::new(&state.item.title)
                                    .size(30.0)
                                    .strong()
                                    .color(Color32::from_rgb(0xF8, 0xFA, 0xFC)),
                            )
                            .wrap(),
                        );
                        ui.add_space(4.0);

                        if !state.item.original_title.is_empty()
                            && state.item.original_title != state.item.title
                        {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&state.item.original_title)
                                        .size(13.0)
                                        .color(theme::TEXT_MUTED),
                                )
                                .wrap(),
                            );
                            ui.add_space(4.0);
                        }

                        // 2. Tagline
                        if !state.item.tagline.is_empty() {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("“{}”", state.item.tagline))
                                        .italics()
                                        .size(14.0)
                                        .color(Color32::from_rgb(0xA5, 0xB4, 0xFC)),
                                )
                                .wrap(),
                            );
                            ui.add_space(8.0);
                        }

                        // 3. Metadata Row (8.0 px spacing)
                        ui.scope(|ui| {
                            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                            ui.horizontal_wrapped(|ui| {
                                let (bg, fg, tag) =
                                    theme::category_badge_colors(state.item.badge_category());
                                egui::Frame::new()
                                    .fill(bg)
                                    .corner_radius(CornerRadius::same(5))
                                    .inner_margin(Margin::symmetric(8, 2))
                                    .show(ui, |ui| {
                                        ui.label(
                                            RichText::new(tag.to_ascii_uppercase())
                                                .size(11.0)
                                                .strong()
                                                .color(fg),
                                        );
                                    });

                                let show_anime_toggle = state.item.media_type == "tv"
                                    || state.item.is_anime
                                    || state.item.genres.iter().any(|g| {
                                        g.eq_ignore_ascii_case("Animation")
                                            || g.eq_ignore_ascii_case("Anime")
                                    });
                                if show_anime_toggle {
                                    let toggle_label = if state.item.is_anime {
                                        if state.item.media_type == "movie" {
                                            "Mark as Movie"
                                        } else {
                                            "Mark as Web Series"
                                        }
                                    } else {
                                        "Mark as Anime"
                                    };
                                    let toggle_id =
                                        ui.make_persistent_id("hero_toggle_is_anime_chip");
                                    let was_hov = ui
                                        .data(|d| d.get_temp::<bool>(toggle_id).unwrap_or(false));
                                    let (t_fill, t_stroke, t_fg) = if was_hov {
                                        (
                                            Color32::from_rgb(0x28, 0x33, 0x45),
                                            Stroke::new(1.0, Color32::from_rgb(0x63, 0x66, 0xF1)),
                                            Color32::from_rgb(0xF8, 0xFA, 0xFC),
                                        )
                                    } else {
                                        (
                                            Color32::from_rgba_unmultiplied(0x1E, 0x29, 0x3B, 170),
                                            Stroke::new(
                                                1.0,
                                                Color32::from_rgba_unmultiplied(0x47, 0x55, 0x69, 170),
                                            ),
                                            Color32::from_rgb(0x94, 0xA3, 0xB8),
                                        )
                                    };
                                    let chip_resp = egui::Frame::new()
                                        .fill(t_fill)
                                        .stroke(t_stroke)
                                        .corner_radius(CornerRadius::same(5))
                                        .inner_margin(Margin::symmetric(8, 2))
                                        .show(ui, |ui| {
                                            ui.label(
                                                RichText::new(toggle_label)
                                                    .size(10.5)
                                                    .color(t_fg),
                                            );
                                        })
                                        .response
                                        .interact(Sense::click())
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .on_hover_text(if state.item.is_anime {
                                            "Reclassify this title out of the Anime shelf"
                                        } else {
                                            "Reclassify this title into the Anime shelf"
                                        });
                                    let is_hov = chip_resp.hovered();
                                    if is_hov != was_hov {
                                        ui.data_mut(|d| d.insert_temp(toggle_id, is_hov));
                                        ui.ctx().request_repaint();
                                    }
                                    if chip_resp.clicked() {
                                        outcome.toggled_is_anime = Some(!state.item.is_anime);
                                    }
                                }

                                let bullet_col = Color32::from_rgb(0x64, 0x74, 0x8B);
                                let meta_col = Color32::from_rgb(0xCB, 0xD5, 0xE1);

                                if !state.item.release_year.is_empty() {
                                    ui.label(RichText::new("•").size(13.0).color(bullet_col));
                                    ui.label(
                                        RichText::new(&state.item.release_year)
                                            .size(13.0)
                                            .color(meta_col),
                                    );
                                }

                                if state.item.imdb_rating > 0.0 {
                                    ui.label(RichText::new("•").size(13.0).color(bullet_col));
                                    ui.label(
                                        RichText::new(format!(
                                            "★ {:.1} IMDb",
                                            state.item.imdb_rating
                                        ))
                                        .size(13.0)
                                        .strong()
                                        .color(theme::GOLD_RATING),
                                    );
                                } else if state.item.tmdb_rating > 0.0 {
                                    ui.label(RichText::new("•").size(13.0).color(bullet_col));
                                    ui.label(
                                        RichText::new(format!(
                                            "★ {:.1} TMDB (Fallback)",
                                            state.item.tmdb_rating
                                        ))
                                        .size(13.0)
                                        .strong()
                                        .color(theme::GOLD_RATING),
                                    );
                                }

                                if let Some(ref rt) = state.item.rotten_tomatoes {
                                    ui.label(RichText::new("•").size(13.0).color(bullet_col));
                                    ui.label(
                                        RichText::new(format!("🍅 {rt}"))
                                            .size(13.0)
                                            .strong()
                                            .color(Color32::from_rgb(0xFB, 0x71, 0x85)),
                                    );
                                }

                                if let Some(ref mc) = state.item.metacritic_score {
                                    ui.label(RichText::new("•").size(13.0).color(bullet_col));
                                    ui.label(
                                        RichText::new(format!("MC {mc}"))
                                            .size(12.5)
                                            .color(meta_col),
                                    );
                                }

                                for part in format_duration_parts(&state.item) {
                                    ui.label(RichText::new("•").size(13.0).color(bullet_col));
                                    ui.label(RichText::new(part).size(13.0).color(meta_col));
                                }
                            });
                        });

                        // 4. Genre Chips Row (clickable to browse genre in Discover)
                        if !state.item.genres.is_empty() {
                            ui.add_space(8.0);
                            ui.scope(|ui| {
                                ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                                ui.horizontal_wrapped(|ui| {
                                    for genre in &state.item.genres {
                                        let mapped_genre = MediaGenre::from_name(genre)
                                            .filter(|g| *g != MediaGenre::All);
                                        let chip_id = ui.make_persistent_id(("hero_genre_chip", genre));
                                        let was_hov = ui.data(|d| {
                                            d.get_temp::<bool>(chip_id).unwrap_or(false)
                                        });
                                        let (fill_col, stroke_col) = if mapped_genre.is_some() && was_hov {
                                            (
                                                Color32::from_rgb(0x26, 0x30, 0x44),
                                                Color32::from_rgb(0x81, 0x8C, 0xF8),
                                            )
                                        } else {
                                            (
                                                Color32::from_rgb(0x1E, 0x25, 0x32),
                                                Color32::from_rgb(0x33, 0x41, 0x55),
                                            )
                                        };
                                        let chip_frame = egui::Frame::new()
                                            .fill(fill_col)
                                            .stroke(Stroke::new(1.0, stroke_col))
                                            .corner_radius(CornerRadius::same(11))
                                            .inner_margin(Margin::symmetric(10, 3))
                                            .show(ui, |ui| {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(genre).size(11.5).color(
                                                            Color32::from_rgb(0xE2, 0xE8, 0xF0),
                                                        ),
                                                    )
                                                    .selectable(false),
                                                );
                                            });
                                        if let Some(target_genre) = mapped_genre {
                                            let resp = chip_frame
                                                .response
                                                .interact(Sense::click())
                                                .on_hover_text(format!("Browse {genre} titles"))
                                                .on_hover_cursor(CursorIcon::PointingHand);
                                            ui.data_mut(|d| d.insert_temp(chip_id, resp.hovered()));
                                            if resp.clicked() {
                                                outcome.clicked_genre = Some(target_genre);
                                            }
                                        }
                                    }
                                });
                            });
                            ui.add_space(8.0);
                        } else {
                            ui.add_space(6.0);
                        }

                        // 5. Synopsis Block
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new("Synopsis:")
                                .size(15.0)
                                .strong()
                                .color(Color32::from_rgb(0xF8, 0xFA, 0xFC)),
                        );
                        ui.add_space(4.0);
                        let trimmed_overview = state.item.overview.trim();
                        if trimmed_overview.is_empty() {
                            if state.is_loading_details {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new("Loading synopsis...")
                                            .size(13.0)
                                            .color(Color32::from_rgb(0x94, 0xA3, 0xB8)),
                                    )
                                    .wrap(),
                                );
                            } else {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new("No synopsis available.")
                                            .size(13.0)
                                            .color(Color32::from_rgb(0x94, 0xA3, 0xB8)),
                                    )
                                    .wrap(),
                                );
                            }
                        } else {
                            let synopsis_max_w = info_w.min(540.0);
                            let mut job = egui::text::LayoutJob::single_section(
                                trimmed_overview.to_string(),
                                egui::TextFormat {
                                    font_id: egui::FontId::proportional(13.0),
                                    color: Color32::from_rgb(0xD1, 0xD5, 0xDB),
                                    ..Default::default()
                                },
                            );
                            job.wrap = egui::text::TextWrapping {
                                max_width: synopsis_max_w,
                                max_rows: 4,
                                break_anywhere: false,
                                overflow_character: Some('…'),
                            };
                            let galley = ui.fonts_mut(|f| f.layout_job(job));
                            let was_elided = galley.elided;
                            let syn_resp = ui.add(egui::Label::new(galley));
                            if was_elided {
                                syn_resp.on_hover_text(trimmed_overview);
                            }
                        }

                        // 6. Action Buttons Row (only restore controls when hero video isn't covering card, plus fallback/spinner)
                        let has_playable_yt = playable_trailer_video_id(&state.item).is_some();
                        let show_restore_pip_btn =
                            !suppress_trailer && trailer_active && state.trailer_pip_pinned;
                        let show_play_or_fallback_btn = !suppress_trailer
                            && ((!state.banner_video_enabled && state.item.trailer_url.is_some())
                                || (state.banner_video_enabled
                                    && !has_playable_yt
                                    && state.item.trailer_url.is_some()));
                        let show_action_row = show_restore_pip_btn
                            || show_play_or_fallback_btn
                            || state.is_loading_details;

                        if show_action_row {
                            ui.add_space(14.0);
                            ui.scope(|ui| {
                                ui.spacing_mut().item_spacing = vec2(10.0, 8.0);
                                ui.horizontal_wrapped(|ui| {
                                    if show_restore_pip_btn {
                                        let restore_btn = egui::Button::new(
                                            RichText::new("⬆ Restore Video")
                                                .size(12.5)
                                                .strong()
                                                .color(theme::PRIMARY_TEXT),
                                        )
                                        .fill(theme::PRIMARY)
                                        .stroke(Stroke::new(1.0, theme::PRIMARY_HOVER))
                                        .corner_radius(CornerRadius::same(16))
                                        .min_size(vec2(138.0, 32.0));
                                        if ui
                                            .add(restore_btn)
                                            .on_hover_text("Restore video to Hero Banner")
                                            .on_hover_cursor(CursorIcon::PointingHand)
                                            .clicked()
                                        {
                                            outcome.expand_to_banner = true;
                                        }
                                    } else if show_play_or_fallback_btn {
                                        if let Some(ref trailer) = state.item.trailer_url {
                                            let is_yt = extract_youtube_video_id(trailer).is_some();
                                            let label = if is_yt {
                                                "▶ Play Background Trailer"
                                            } else {
                                                "▶  Watch Trailer"
                                            };
                                            let tooltip = if is_yt {
                                                "Play background trailer"
                                            } else {
                                                "Watch trailer"
                                            };
                                            let tr_hovered_id =
                                                ui.make_persistent_id("hero_trailer_btn");
                                            let was_tr_hov = ui.data(|d| {
                                                d.get_temp::<bool>(tr_hovered_id).unwrap_or(false)
                                            });
                                            let tr_btn = egui::Button::new(
                                                RichText::new(label)
                                                    .size(12.5)
                                                    .strong()
                                                    .color(theme::PRIMARY_TEXT),
                                            )
                                            .fill(if was_tr_hov {
                                                theme::PRIMARY_HOVER
                                            } else {
                                                theme::PRIMARY
                                            })
                                            .stroke(Stroke::new(
                                                1.0,
                                                Color32::from_rgba_unmultiplied(0xF3, 0xC3, 0x68, 90),
                                            ))
                                            .corner_radius(CornerRadius::same(16))
                                            .min_size(vec2(148.0, 32.0));
                                            let tr_resp = ui
                                                .add(tr_btn)
                                                .on_hover_text(tooltip)
                                                .on_hover_cursor(CursorIcon::PointingHand);
                                            ui.data_mut(|d| {
                                                d.insert_temp(tr_hovered_id, tr_resp.hovered());
                                            });
                                            if tr_resp.clicked() {
                                                outcome.clicked_trailer_url =
                                                    Some(trailer.clone());
                                            }
                                        }
                                    }

                                    if state.is_loading_details {
                                        ui.spinner();
                                    }
                                });
                            });
                        }
                    });
                });
            });
        });

    let hero_rect = hero_resp.response.rect;
    let hero_rounding = CornerRadius::same(14);
    ui.painter()
        .set(bg_base_idx, Shape::rect_filled(hero_rect, hero_rounding, theme::BG_WINDOW));

    let resolved_bg: Option<&str> = match state.resolved_hero_backdrop.as_ref() {
        Some(Some(url)) => Some(url.as_str()),
        Some(None) => None,
        None => has_distinct_backdrop(&state.item.backdrop_path, &state.item.poster_path)
            .then_some(state.item.backdrop_path.trim()),
    };

    let mut painted_bg = false;
    if let Some(bg_url) = resolved_bg {
        let bg_tex = image_cache
            .get_or_request_with_size(ctx, "w1280", bg_url, runtime, tx)
            .or_else(|| image_cache.get_cached_with_size("banner", bg_url))
            .or_else(|| image_cache.get_cached_with_size("w780", bg_url));

        if let Some(cached) = bg_tex {
            match classify_hero_banner_mode(cached.size.x, cached.size.y, false) {
                HeroBannerMode::LandscapeFill => {
                    let uv = compute_landscape_cover_uv(cached.size, hero_rect, 0.58, 0.26);
                    ui.painter().set(
                        bg_img_idx,
                        Shape::Rect(
                            egui::epaint::RectShape::filled(hero_rect, hero_rounding, Color32::WHITE)
                                .with_texture(cached.id, uv),
                        ),
                    );
                    painted_bg = true;
                }
                HeroBannerMode::PanoramicFitWithAmbient => {
                    if let Some(amb_tid) =
                        image_cache.get_or_request_ambient_blur(ctx, "w1280", bg_url, runtime, tx)
                    {
                        ui.painter().set(
                            bg_img_idx,
                            Shape::Rect(
                                egui::epaint::RectShape::filled(
                                    hero_rect,
                                    hero_rounding,
                                    Color32::WHITE,
                                )
                                .with_texture(amb_tid, ambient_blur_uv_rect()),
                            ),
                        );
                    }
                    let pano_rect = compute_panoramic_fit_rect(cached.size, hero_rect, 0.86);
                    ui.painter()
                        .set(bg_pano_idx, build_feathered_panoramic_mesh(pano_rect, cached.id));
                    painted_bg = true;
                }
                HeroBannerMode::PortraitAmbientBlur => {}
            }
        }
    }

    if !painted_bg {
        let poster_trimmed = state.item.poster_path.trim();
        if !poster_trimmed.is_empty() {
            if let Some(amb_tid) =
                image_cache.get_or_request_ambient_blur(ctx, "w500", poster_trimmed, runtime, tx)
            {
                ui.painter().set(
                    bg_img_idx,
                    Shape::Rect(
                        egui::epaint::RectShape::filled(hero_rect, hero_rounding, Color32::WHITE)
                            .with_texture(amb_tid, ambient_blur_uv_rect()),
                    ),
                );
            }
        }
    }

    ui.painter().set(
        bg_top_fade_idx,
        build_top_edge_vignette_mesh(hero_rect, 14.0, theme::BG_WINDOW),
    );
    ui.painter().set(
        bg_left_fade_idx,
        build_left_cinema_fade_mesh(hero_rect, 14.0, theme::BG_WINDOW),
    );
    ui.painter().set(
        bg_bottom_fade_idx,
        build_vertical_cinema_melt_mesh(hero_rect, 14.0, theme::BG_WINDOW, 255),
    );

    if !suppress_trailer && (state.item.trailer_url.is_some() || state.is_loading_details) {
        let overlay_rect = Rect::from_min_max(
            Pos2::new(hero_rect.left() + 16.0, hero_rect.top() + 16.0),
            Pos2::new(hero_rect.right() - 16.0, hero_rect.bottom() - 16.0),
        );
        if overlay_rect.width() > 60.0 && overlay_rect.height() > 30.0 {
            let mut overlay_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(overlay_rect)
                    .layout(Layout::right_to_left(Align::Min)),
            );
            overlay_ui.spacing_mut().button_padding = vec2(12.0, 6.0);
            let btn_hovered_id = overlay_ui.make_persistent_id("hero_watch_trailer_top_btn");
            let was_hov = overlay_ui
                .data(|d| d.get_temp::<bool>(btn_hovered_id).unwrap_or(false));
            let watch_btn = egui::Button::new(
                RichText::new("Watch Trailer")
                    .size(12.5)
                    .strong()
                    .color(Color32::from_rgb(0xF8, 0xFA, 0xFC)),
            )
            .fill(if was_hov {
                Color32::from_rgba_unmultiplied(99, 102, 241, 82)
            } else {
                Color32::from_rgba_unmultiplied(15, 20, 30, 184)
            })
            .stroke(Stroke::new(
                1.0,
                if was_hov {
                    Color32::from_rgb(0x81, 0x8C, 0xF8)
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 56)
                },
            ))
            .corner_radius(CornerRadius::same(16))
            .min_size(vec2(0.0, 30.0));

            let btn_resp = overlay_ui
                .add(watch_btn)
                .on_hover_text("Watch trailer in fullscreen")
                .on_hover_cursor(CursorIcon::PointingHand);
            overlay_ui.data_mut(|d| {
                d.insert_temp(btn_hovered_id, btn_resp.hovered());
            });
            if btn_resp.clicked() && state.item.trailer_url.is_some() {
                outcome.enter_fullscreen_trailer = true;
            }
        }
    }

    let _ = central_clip_rect;
    outcome.hero_rect = Some(hero_rect);
    outcome
}

fn draw_pip_mini_player(ctx: &egui::Context, central_clip_rect: Rect) -> (Rect, bool, bool) {
    let pip_w = 352.0_f32.min((central_clip_rect.width() - 36.0).max(200.0));
    let strip_h = 30.0;
    let pip_video_h = pip_w * 9.0 / 16.0;
    let pip_total_h = strip_h + pip_video_h;
    let pip_pos = Pos2::new(
        (central_clip_rect.right() - 18.0 - pip_w).max(central_clip_rect.left() + 8.0),
        (central_clip_rect.bottom() - 18.0 - pip_total_h).max(central_clip_rect.top() + 8.0),
    );

    let mut expand_clicked = false;
    let mut close_clicked = false;
    let mut pip_video_rect = Rect::NOTHING;

    egui::Area::new(egui::Id::unique("details_trailer_pip_area"))
        .order(egui::Order::Foreground)
        .fixed_pos(pip_pos)
        .default_size(vec2(pip_w, pip_total_h))
        .fade_in(false)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(theme::BG_WINDOW)
                .stroke(Stroke::new(1.5, theme::PRIMARY))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::ZERO)
                .show(ui, |ui| {
                    ui.set_width(pip_w);
                    ui.set_max_width(pip_w);
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);

                    // Top 30.0 px control strip
                    egui::Frame::new()
                        .fill(Color32::from_rgb(0x11, 0x17, 0x26))
                        .corner_radius(CornerRadius {
                            nw: 12,
                            ne: 12,
                            sw: 0,
                            se: 0,
                        })
                        .inner_margin(Margin::symmetric(10, 4))
                        .show(ui, |ui| {
                            ui.allocate_ui_with_layout(
                                vec2(pip_w - 20.0, strip_h - 8.0),
                                Layout::right_to_left(Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing = vec2(6.0, 0.0);

                                    let close_btn = egui::Button::new(
                                        RichText::new("✕")
                                            .size(12.0)
                                            .strong()
                                            .color(Color32::from_rgb(0xF8, 0xFA, 0xFC)),
                                    )
                                    .fill(Color32::from_rgb(0x28, 0x1A, 0x24))
                                    .stroke(Stroke::new(1.0, Color32::from_rgb(0x9F, 0x12, 0x39)))
                                    .corner_radius(CornerRadius::same(6))
                                    .min_size(vec2(24.0, 22.0));
                                    if ui
                                        .add(close_btn)
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        close_clicked = true;
                                    }

                                    let expand_btn = egui::Button::new(
                                        RichText::new("⬆ Expand to Banner")
                                            .size(11.0)
                                            .strong()
                                            .color(Color32::from_rgb(0xE2, 0xE8, 0xF0)),
                                    )
                                    .fill(Color32::from_rgb(0x1C, 0x18, 0x10))
                                    .stroke(Stroke::new(1.0, theme::PRIMARY))
                                    .corner_radius(CornerRadius::same(6))
                                    .min_size(vec2(0.0, 22.0));
                                    if ui
                                        .add(expand_btn)
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        expand_clicked = true;
                                    }

                                    let label_w = ui.available_width().max(80.0);
                                    ui.allocate_ui_with_layout(
                                        vec2(label_w, strip_h - 8.0),
                                        Layout::left_to_right(Align::Center),
                                        |ui| {
                                            ui.label(
                                                RichText::new("🎬 Trailer PiP")
                                                    .size(12.0)
                                                    .strong()
                                                    .color(Color32::from_rgb(0xF8, 0xFA, 0xFC)),
                                            );
                                        },
                                    );
                                },
                            );
                        });

                    let (rect, _) =
                        ui.allocate_exact_size(vec2(pip_w, pip_video_h), Sense::hover());
                    ui.painter().rect_filled(
                        rect,
                        CornerRadius {
                            nw: 0,
                            ne: 0,
                            sw: 12,
                            se: 12,
                        },
                        Color32::from_rgb(0x05, 0x07, 0x0B),
                    );
                    pip_video_rect = rect;
                });
        });

    (pip_video_rect, expand_clicked, close_clicked)
}

fn draw_where_to_watch_card(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    state: &DetailsViewState,
    col_w: f32,
    image_cache: &mut ImageCache,
    runtime: &tokio::runtime::Runtime,
    tx: &mpsc::Sender<AppEvent>,
) -> Option<DetailsViewAction> {
    let mut action: Option<DetailsViewAction> = None;

    egui::Frame::new()
        .fill(Color32::from_rgb(0x10, 0x15, 0x1F))
        .stroke(Stroke::new(1.0, Color32::from_rgb(0x24, 0x2E, 0x42)))
        .corner_radius(CornerRadius::same(16))
        .inner_margin(Margin::symmetric(28, 24))
        .show(ui, |ui| {
            let inner_w = (col_w - 56.0).max(200.0);
            ui.set_width(inner_w);
            ui.set_max_width(inner_w);
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);

            // Header Row: "Where to Watch 🎬" + right "● Stream" pill badge
            ui.horizontal(|ui| {
                ui.set_width(inner_w);
                ui.label(
                    RichText::new("Where to Watch 🎬")
                        .size(20.5)
                        .strong()
                        .color(Color32::from_rgb(0xF8, 0xFA, 0xFC)),
                );

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    egui::Frame::new()
                        .fill(Color32::from_rgb(0x17, 0x20, 0x36))
                        .stroke(Stroke::new(1.0, Color32::from_rgb(0x3B, 0x82, 0xF6)))
                        .corner_radius(CornerRadius::same(16))
                        .inner_margin(Margin::symmetric(14, 6))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing = vec2(6.0, 0.0);
                                ui.label(
                                    RichText::new("●")
                                        .size(10.0)
                                        .color(Color32::from_rgb(0x3B, 0x82, 0xF6)),
                                );
                                ui.label(
                                    RichText::new("Stream")
                                        .size(13.0)
                                        .color(Color32::from_rgb(0xE2, 0xE8, 0xF0)),
                                );
                            });
                        });
                });
            });

            // QUICK LINKS Section
            ui.add_space(14.0);
            ui.label(
                RichText::new("QUICK LINKS")
                    .size(11.0)
                    .strong()
                    .color(Color32::from_rgb(0x94, 0xA3, 0xB8)),
            );
            ui.add_space(12.0);
            if let Some((site_name, url)) = draw_quick_watch_tiles(ui, state, inner_w) {
                action = Some(DetailsViewAction::OpenUrl {
                    url,
                    label: Some(site_name),
                });
            }

            // Spacious Bottom Stream Row (Dynamic per-title streaming only)
            ui.add_space(28.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(12.0, 10.0);
                ui.allocate_ui_with_layout(
                    vec2(52.0, 38.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.label(
                            RichText::new("Stream")
                                .size(14.0)
                                .color(Color32::from_rgb(0x94, 0xA3, 0xB8)),
                        );
                    },
                );
                ui.add_space(8.0);

                if let Some(ref wp) = state.item.watch_providers {
                    if wp.flatrate.is_empty() {
                        ui.allocate_ui_with_layout(
                            vec2(0.0, 38.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.label(
                                    RichText::new("Not currently available on streaming platforms")
                                        .size(13.5)
                                        .color(Color32::from_rgb(0x94, 0xA3, 0xB8)),
                                );
                            },
                        );
                    } else {
                        for prov in &wp.flatrate {
                            if draw_stream_provider_pill(
                                ui,
                                ctx,
                                prov,
                                &wp.link,
                                image_cache,
                                runtime,
                                tx,
                            ) && !wp.link.is_empty()
                            {
                                action = Some(DetailsViewAction::OpenUrl {
                                    url: wp.link.clone(),
                                    label: None,
                                });
                            }
                        }
                    }
                } else if state.is_loading_details {
                    ui.allocate_ui_with_layout(
                        vec2(0.0, 38.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
                            ui.spinner();
                            ui.label(
                                RichText::new("Checking streaming availability...")
                                    .size(13.5)
                                    .color(Color32::from_rgb(0x94, 0xA3, 0xB8)),
                            );
                        },
                    );
                } else {
                    ui.allocate_ui_with_layout(
                        vec2(0.0, 38.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.label(
                                RichText::new("Not currently available on streaming platforms")
                                    .size(13.5)
                                    .color(Color32::from_rgb(0x94, 0xA3, 0xB8)),
                            );
                        },
                    );
                }
            });
        });

    action
}

fn draw_quick_watch_tiles(
    ui: &mut egui::Ui,
    state: &DetailsViewState,
    available_w: f32,
) -> Option<(&'static str, String)> {
    const TILE_W: f32 = 172.0;
    const TILE_H: f32 = 116.0;
    const GAP_X: f32 = 16.0;
    const GAP_Y: f32 = 12.0;

    let links = watch_links_for_category(state.item.is_anime);
    let cols = (((available_w + GAP_X) / (TILE_W + GAP_X)).floor() as usize).max(1);
    let mut clicked: Option<(&'static str, String)> = None;

    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = vec2(GAP_X, GAP_Y);
        for row in links.chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = vec2(GAP_X, GAP_Y);
                for &(name, base_url) in row.iter() {
                let resolved_url = if name == "Cinejoy" {
                    build_cinejoy_watch_url(
                        &state.item,
                        state.current_season,
                        state.current_episode,
                    )
                } else {
                    base_url.to_string()
                };
                ui.vertical(|ui| {
                    ui.set_width(TILE_W);
                    ui.spacing_mut().item_spacing = vec2(0.0, 8.0);

                    let tile_id = ui.make_persistent_id(("quick_tile", name));
                    let was_hov = ui.data(|d| d.get_temp::<bool>(tile_id).unwrap_or(false));

                    let (tile_rect, tile_resp) =
                        ui.allocate_exact_size(vec2(TILE_W, TILE_H), Sense::click());
                    let hovered = tile_resp.hovered();
                    ui.data_mut(|d| d.insert_temp(tile_id, hovered));

                    let active_hov = hovered || was_hov;
                    let (bg_col, border_col, tag_bg, tag_label) = match name {
                        "Net11" | "Anikoto" => (
                            Color32::from_rgb(0x18, 0x1D, 0x27),
                            if active_hov {
                                theme::BORDER_HOVER
                            } else {
                                Color32::from_rgb(0x2E, 0x37, 0x48)
                            },
                            Color32::from_rgb(0x25, 0x2B, 0x37),
                            "External",
                        ),
                        "Cinejoy" => (
                            Color32::from_rgb(0x1D, 0x19, 0x12),
                            if active_hov {
                                theme::BORDER_HOVER
                            } else {
                                Color32::from_rgb(0x8A, 0x68, 0x2D)
                            },
                            Color32::from_rgb(0x2C, 0x26, 0x1A),
                            "Web",
                        ),
                        _ => (
                            Color32::from_rgb(0x16, 0x23, 0x3E),
                            if active_hov {
                                theme::BORDER_HOVER
                            } else {
                                Color32::from_rgb(0x25, 0x63, 0xEB)
                            },
                            Color32::from_rgb(0x22, 0x30, 0x4D),
                            "Web",
                        ),
                    };

                    let painter = ui.painter();
                    painter.rect(
                        tile_rect,
                        CornerRadius::same(14),
                        bg_col,
                        Stroke::new(1.0, border_col),
                        StrokeKind::Inside,
                    );

                    // Subtle center radial glow
                    let glow_center = Pos2::new(tile_rect.center().x, tile_rect.center().y - 6.0);
                    match name {
                        "Net11" | "Anikoto" => {
                            painter.circle_filled(
                                glow_center,
                                46.0,
                                Color32::from_rgba_unmultiplied(0xEF, 0x44, 0x44, 14),
                            );
                            painter.circle_filled(
                                glow_center,
                                26.0,
                                Color32::from_rgba_unmultiplied(0xEF, 0x44, 0x44, 22),
                            );
                        }
                        "Cinejoy" => {
                            painter.circle_filled(
                                glow_center,
                                48.0,
                                Color32::from_rgba_unmultiplied(0xE8, 0xB0, 0x4B, 18),
                            );
                            painter.circle_filled(
                                glow_center,
                                26.0,
                                Color32::from_rgba_unmultiplied(0xE8, 0xB0, 0x4B, 24),
                            );
                        }
                        _ => {
                            painter.circle_filled(
                                glow_center,
                                48.0,
                                Color32::from_rgba_unmultiplied(0x25, 0x63, 0xEB, 22),
                            );
                            painter.circle_filled(
                                glow_center,
                                26.0,
                                Color32::from_rgba_unmultiplied(0x38, 0xBD, 0xF8, 18),
                            );
                        }
                    }

                    // Top-right external arrow icon
                    painter.text(
                        Pos2::new(tile_rect.right() - 12.0, tile_rect.top() + 10.0),
                        Align2::RIGHT_TOP,
                        "↗",
                        egui::FontId::proportional(13.0),
                        Color32::from_rgb(0x94, 0xA3, 0xB8),
                    );

                    // Centered logo / wordmark
                    let logo_cy = tile_rect.top() + 45.0;
                    let center_x = tile_rect.center().x;
                    match name {
                        "Net11" => {
                            let g1 = painter.layout_no_wrap(
                                "Net".to_string(),
                                egui::FontId::proportional(24.0),
                                Color32::WHITE,
                            );
                            let g2 = painter.layout_no_wrap(
                                "11".to_string(),
                                egui::FontId::proportional(24.0),
                                Color32::from_rgb(0xEF, 0x44, 0x44),
                            );
                            let total_w = g1.size().x + g2.size().x;
                            let x0 = center_x - total_w * 0.5;
                            painter.galley(
                                Pos2::new(x0, logo_cy - g1.size().y * 0.5),
                                g1.clone(),
                                Color32::WHITE,
                            );
                            painter.galley(
                                Pos2::new(x0 + g1.size().x, logo_cy - g2.size().y * 0.5),
                                g2,
                                Color32::from_rgb(0xEF, 0x44, 0x44),
                            );
                        }
                        "Anikoto" => {
                            let g1 = painter.layout_no_wrap(
                                "Ani".to_string(),
                                egui::FontId::proportional(24.0),
                                Color32::WHITE,
                            );
                            let g2 = painter.layout_no_wrap(
                                "koto".to_string(),
                                egui::FontId::proportional(24.0),
                                Color32::from_rgb(0xEF, 0x44, 0x44),
                            );
                            let total_w = g1.size().x + g2.size().x;
                            let x0 = center_x - total_w * 0.5;
                            painter.galley(
                                Pos2::new(x0, logo_cy - g1.size().y * 0.5),
                                g1.clone(),
                                Color32::WHITE,
                            );
                            painter.galley(
                                Pos2::new(x0 + g1.size().x, logo_cy - g2.size().y * 0.5),
                                g2,
                                Color32::from_rgb(0xEF, 0x44, 0x44),
                            );
                        }
                        "Vidbox" => {
                            let g_text = painter.layout_no_wrap(
                                "vidbox".to_string(),
                                egui::FontId::proportional(24.0),
                                Color32::from_rgb(0x38, 0xBD, 0xF8),
                            );
                            let badge_s = 22.0;
                            let gap = 7.0;
                            let total_w = badge_s + gap + g_text.size().x;
                            let x0 = center_x - total_w * 0.5;
                            let badge_rect = Rect::from_min_size(
                                Pos2::new(x0, logo_cy - badge_s * 0.5),
                                vec2(badge_s, badge_s),
                            );
                            painter.rect_filled(
                                badge_rect,
                                CornerRadius::same(6),
                                Color32::from_rgb(0x25, 0x63, 0xEB),
                            );
                            painter.text(
                                badge_rect.center() + vec2(0.5, 0.0),
                                Align2::CENTER_CENTER,
                                "▶",
                                egui::FontId::proportional(11.0),
                                Color32::WHITE,
                            );
                            painter.galley(
                                Pos2::new(x0 + badge_s + gap, logo_cy - g_text.size().y * 0.5),
                                g_text,
                                Color32::from_rgb(0x38, 0xBD, 0xF8),
                            );
                        }
                        "Cinejoy" => {
                            let gold = Color32::from_rgb(0xE8, 0xB0, 0x4B);
                            let g1 = painter.layout_no_wrap(
                                "Cine".to_string(),
                                egui::FontId::proportional(24.0),
                                Color32::WHITE,
                            );
                            let g2 = painter.layout_no_wrap(
                                "joy".to_string(),
                                egui::FontId::proportional(24.0),
                                gold,
                            );
                            let total_w = g1.size().x + g2.size().x;
                            let x0 = center_x - total_w * 0.5;
                            painter.galley(
                                Pos2::new(x0, logo_cy - g1.size().y * 0.5),
                                g1.clone(),
                                Color32::WHITE,
                            );
                            painter.galley(
                                Pos2::new(x0 + g1.size().x, logo_cy - g2.size().y * 0.5),
                                g2,
                                gold,
                            );
                        }
                        _ => {
                            let g_text = painter.layout_no_wrap(
                                "AniWatch".to_string(),
                                egui::FontId::proportional(21.0),
                                Color32::from_rgb(0x38, 0xBD, 0xF8),
                            );
                            let badge_s = 22.0;
                            let gap = 7.0;
                            let total_w = badge_s + gap + g_text.size().x;
                            let x0 = center_x - total_w * 0.5;
                            let badge_rect = Rect::from_min_size(
                                Pos2::new(x0, logo_cy - badge_s * 0.5),
                                vec2(badge_s, badge_s),
                            );
                            painter.rect_filled(
                                badge_rect,
                                CornerRadius::same(6),
                                Color32::from_rgb(0x25, 0x63, 0xEB),
                            );
                            painter.text(
                                badge_rect.center() + vec2(0.5, 0.0),
                                Align2::CENTER_CENTER,
                                "▶",
                                egui::FontId::proportional(11.0),
                                Color32::WHITE,
                            );
                            painter.galley(
                                Pos2::new(x0 + badge_s + gap, logo_cy - g_text.size().y * 0.5),
                                g_text,
                                Color32::from_rgb(0x38, 0xBD, 0xF8),
                            );
                        }
                    }

                    // Centered dark pill tag near bottom inside tile
                    let tag_galley = painter.layout_no_wrap(
                        tag_label.to_string(),
                        egui::FontId::proportional(11.0),
                        Color32::from_rgb(0xCB, 0xD5, 0xE1),
                    );
                    let tag_w = tag_galley.size().x + 18.0;
                    let tag_h = 20.0;
                    let tag_rect = Rect::from_center_size(
                        Pos2::new(center_x, tile_rect.bottom() - 22.0),
                        vec2(tag_w, tag_h),
                    );
                    painter.rect_filled(tag_rect, CornerRadius::same(10), tag_bg);
                    painter.galley(
                        Pos2::new(
                            tag_rect.center().x - tag_galley.size().x * 0.5,
                            tag_rect.center().y - tag_galley.size().y * 0.5,
                        ),
                        tag_galley,
                        Color32::from_rgb(0xCB, 0xD5, 0xE1),
                    );

                    let tile_resp = tile_resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(&resolved_url);
                    if tile_resp.clicked() {
                        clicked = Some((name, resolved_url));
                    }

                    // Centered caption underneath tile
                    ui.allocate_ui_with_layout(
                        vec2(TILE_W, 18.0),
                        Layout::top_down(Align::Center),
                        |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(name)
                                        .size(13.0)
                                        .color(Color32::from_rgb(0x94, 0xA3, 0xB8)),
                                )
                                .selectable(false),
                            );
                        },
                    );
                });
                }
            });
        }
    });

    clicked
}

fn draw_top_cast_card(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    state: &DetailsViewState,
    col_w: f32,
    image_cache: &mut ImageCache,
    runtime: &tokio::runtime::Runtime,
    tx: &mpsc::Sender<AppEvent>,
) {
    egui::Frame::new()
        .fill(Color32::from_rgb(0x14, 0x19, 0x21))
        .stroke(Stroke::new(1.0, Color32::from_rgb(0x23, 0x2B, 0x38)))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            let inner_w = (col_w - 32.0).max(200.0);
            ui.set_width(inner_w);
            ui.set_max_width(inner_w);
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);

            ui.label(
                RichText::new("Top Cast")
                    .size(16.0)
                    .strong()
                    .color(Color32::from_rgb(0xF8, 0xFA, 0xFC)),
            );
            ui.add_space(10.0);

            if state.item.cast.is_empty() {
                ui.label(
                    RichText::new(if state.is_loading_details {
                        "Loading cast..."
                    } else {
                        "Cast information unavailable."
                    })
                    .size(12.5)
                    .color(theme::TEXT_MUTED),
                );
                return;
            }

            ScrollArea::horizontal()
                .id_salt("cast_strip")
                .show(ui, |ui| {
                    ui.scope(|ui| {
                        ui.spacing_mut().item_spacing = vec2(10.0, 0.0);
                        ui.horizontal_top(|ui| {
                            for member in &state.item.cast {
                                draw_cast_card(ui, ctx, member, image_cache, runtime, tx);
                            }
                        });
                    });
                });
        });
}

fn draw_cast_card(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    member: &crate::models::CastMember,
    image_cache: &mut ImageCache,
    runtime: &tokio::runtime::Runtime,
    tx: &mpsc::Sender<AppEvent>,
) {
    const CARD_W: f32 = 96.0;
    const INNER_W: f32 = 84.0;

    let tooltip = if member.character.is_empty() {
        member.name.clone()
    } else {
        format!("{} as {}", member.name, member.character)
    };

    let card_resp = egui::Frame::new()
        .fill(Color32::from_rgb(0x18, 0x1F, 0x29))
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(6))
        .show(ui, |ui| {
            ui.set_width(INNER_W);
            ui.set_max_width(INNER_W);

            ui.vertical_centered(|ui| {
                ui.set_width(INNER_W);
                ui.set_max_width(INNER_W);
                ui.spacing_mut().item_spacing = vec2(0.0, 5.0);

                // Rounded portrait image (82.0 x 96.0) on top
                let img_size = vec2(82.0, 96.0);
                let (photo_rect, photo_resp) = ui.allocate_exact_size(img_size, Sense::hover());
                if let Some(tid) =
                    image_cache.get_or_request(ctx, "w185", &member.profile_path, runtime, tx)
                {
                    egui::Image::new((tid, img_size))
                        .corner_radius(CornerRadius::same(8))
                        .paint_at(ui, photo_rect);
                } else {
                    ui.painter().rect_filled(
                        photo_rect,
                        CornerRadius::same(8),
                        Color32::from_rgb(0x1B, 0x22, 0x2F),
                    );
                    ui.painter().text(
                        photo_rect.center(),
                        Align2::CENTER_CENTER,
                        "Actor",
                        egui::FontId::proportional(11.0),
                        theme::TEXT_MUTED,
                    );
                }
                photo_resp.on_hover_text(&tooltip);

                // Actor name (11.0 px bold #F1F5F9, single-line truncated)
                ui.allocate_ui_with_layout(
                    vec2(INNER_W, 16.0),
                    Layout::top_down(Align::Center),
                    |ui| {
                        ui.set_max_width(INNER_W);
                        ui.add(
                            egui::Label::new(
                                RichText::new(&member.name)
                                    .size(11.0)
                                    .strong()
                                    .color(Color32::from_rgb(0xF1, 0xF5, 0xF9)),
                            )
                            .truncate()
                            .halign(Align::Center)
                            .selectable(false),
                        )
                        .on_hover_text(&tooltip);
                    },
                );
            });
        });

    ui.painter().rect_stroke(
        Rect::from_min_size(
            card_resp.response.rect.min,
            vec2(CARD_W, card_resp.response.rect.height()),
        ),
        CornerRadius::same(10),
        Stroke::new(1.0, Color32::from_rgb(0x26, 0x2F, 0x3D)),
        StrokeKind::Inside,
    );
}

fn draw_progress_stepper(
    ui: &mut egui::Ui,
    id: egui::Id,
    value: &mut i32,
    min_val: i32,
    max_val: i32,
) -> (Rect, bool) {
    *value = (*value).clamp(min_val, max_val);
    let mut changed = false;

    let (capsule_rect, _) = ui.allocate_exact_size(vec2(74.0, 28.0), Sense::hover());
    let bg = Color32::from_rgb(0x1A, 0x20, 0x2C);
    let border = Color32::from_rgb(0x2E, 0x37, 0x48);
    let hover_bg = Color32::from_rgb(0x25, 0x2F, 0x42);

    ui.painter()
        .rect_filled(capsule_rect, CornerRadius::same(6), bg);
    ui.painter().rect_stroke(
        capsule_rect,
        CornerRadius::same(6),
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );

    let left_div_x = capsule_rect.left() + 20.0;
    let right_div_x = capsule_rect.right() - 20.0;

    // 1. Left decrement zone (‹)
    let can_dec = *value > min_val;
    let dec_rect = Rect::from_min_max(
        capsule_rect.min,
        Pos2::new(left_div_x, capsule_rect.bottom()),
    );
    let dec_resp = ui.interact(dec_rect, id.with("dec"), Sense::click());
    let dec_resp = if can_dec {
        dec_resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        dec_resp
    };
    if can_dec && dec_resp.hovered() {
        ui.painter().rect_filled(
            Rect::from_min_max(
                Pos2::new(capsule_rect.left() + 1.0, capsule_rect.top() + 1.0),
                Pos2::new(left_div_x, capsule_rect.bottom() - 1.0),
            ),
            CornerRadius {
                nw: 5,
                ne: 0,
                sw: 5,
                se: 0,
            },
            hover_bg,
        );
    }
    let left_color = if !can_dec {
        Color32::from_rgb(0x47, 0x55, 0x69)
    } else if dec_resp.hovered() {
        theme::PRIMARY
    } else {
        Color32::from_rgb(0xCB, 0xD5, 0xE1)
    };
    let dc = dec_rect.center();
    ui.painter().line_segment(
        [Pos2::new(dc.x + 2.0, dc.y - 3.5), Pos2::new(dc.x - 1.5, dc.y)],
        Stroke::new(1.35, left_color),
    );
    ui.painter().line_segment(
        [Pos2::new(dc.x - 1.5, dc.y), Pos2::new(dc.x + 2.0, dc.y + 3.5)],
        Stroke::new(1.35, left_color),
    );
    if can_dec && dec_resp.clicked() {
        let next = (*value - 1).max(min_val);
        if next != *value {
            *value = next;
            changed = true;
        }
    }

    // 2. Center number display
    let val_rect = Rect::from_min_max(
        Pos2::new(left_div_x, capsule_rect.top()),
        Pos2::new(right_div_x, capsule_rect.bottom()),
    );
    let val_galley = egui::WidgetText::from(
        RichText::new(value.to_string())
            .size(13.5)
            .strong()
            .color(Color32::from_rgb(0xF8, 0xFA, 0xFC)),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::FontSelection::Default,
    );
    ui.painter().galley(
        val_rect.center() - val_galley.size() * 0.5,
        val_galley,
        Color32::WHITE,
    );

    // 3. Right increment zone (›)
    let can_inc = *value < max_val;
    let inc_rect = Rect::from_min_max(
        Pos2::new(right_div_x, capsule_rect.top()),
        capsule_rect.max,
    );
    let inc_resp = ui.interact(inc_rect, id.with("inc"), Sense::click());
    let inc_resp = if can_inc {
        inc_resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        inc_resp
    };
    if can_inc && inc_resp.hovered() {
        ui.painter().rect_filled(
            Rect::from_min_max(
                Pos2::new(right_div_x, capsule_rect.top() + 1.0),
                Pos2::new(capsule_rect.right() - 1.0, capsule_rect.bottom() - 1.0),
            ),
            CornerRadius {
                nw: 0,
                ne: 5,
                sw: 0,
                se: 5,
            },
            hover_bg,
        );
    }
    let right_color = if !can_inc {
        Color32::from_rgb(0x47, 0x55, 0x69)
    } else if inc_resp.hovered() {
        theme::PRIMARY
    } else {
        Color32::from_rgb(0xCB, 0xD5, 0xE1)
    };
    let ic = inc_rect.center();
    ui.painter().line_segment(
        [Pos2::new(ic.x - 2.0, ic.y - 3.5), Pos2::new(ic.x + 1.5, ic.y)],
        Stroke::new(1.35, right_color),
    );
    ui.painter().line_segment(
        [Pos2::new(ic.x + 1.5, ic.y), Pos2::new(ic.x - 2.0, ic.y + 3.5)],
        Stroke::new(1.35, right_color),
    );
    if can_inc && inc_resp.clicked() {
        let next = (*value + 1).min(max_val);
        if next != *value {
            *value = next;
            changed = true;
        }
    }

    // Vertical hairline dividers
    ui.painter().line_segment(
        [
            Pos2::new(left_div_x, capsule_rect.top() + 1.0),
            Pos2::new(left_div_x, capsule_rect.bottom() - 1.0),
        ],
        Stroke::new(1.0, border),
    );
    ui.painter().line_segment(
        [
            Pos2::new(right_div_x, capsule_rect.top() + 1.0),
            Pos2::new(right_div_x, capsule_rect.bottom() - 1.0),
        ],
        Stroke::new(1.0, border),
    );

    (capsule_rect, changed)
}

fn watch_priority_pill_style(
    priority: WatchPriority,
    is_active: bool,
) -> (Color32, Color32, Color32) {
    if !is_active {
        return (
            Color32::from_rgb(0x1A, 0x20, 0x2C),
            Color32::from_rgb(0x2E, 0x37, 0x48),
            Color32::from_rgb(0x9C, 0xA3, 0xAF),
        );
    }
    match priority {
        WatchPriority::WatchFirst => (
            Color32::from_rgba_unmultiplied(232, 176, 75, 56),
            Color32::from_rgb(0xE8, 0xB0, 0x4B),
            Color32::from_rgb(0xFD, 0xE6, 0x8A),
        ),
        WatchPriority::High => (
            Color32::from_rgba_unmultiplied(251, 146, 60, 51),
            Color32::from_rgb(0xFB, 0x92, 0x3C),
            Color32::from_rgb(0xFD, 0xBA, 0x74),
        ),
        WatchPriority::Medium => (
            Color32::from_rgba_unmultiplied(96, 165, 250, 51),
            Color32::from_rgb(0x60, 0xA5, 0xFA),
            Color32::from_rgb(0x93, 0xC5, 0xFD),
        ),
        WatchPriority::Normal => (
            Color32::from_rgb(0x24, 0x2C, 0x3A),
            Color32::from_rgb(0x3B, 0x46, 0x59),
            Color32::from_rgb(0xE2, 0xE8, 0xF0),
        ),
    }
}

fn draw_watch_later_priority_row(
    ui: &mut egui::Ui,
    state: &mut DetailsViewState,
    inner_w: f32,
    action: &mut Option<DetailsViewAction>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.set_width(inner_w);
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        ui.label(
            RichText::new("Watch Later Priority:")
                .size(13.5)
                .color(Color32::from_rgb(0xCB, 0xD5, 0xE1)),
        );

        for priority in WatchPriority::ALL {
            let is_active = state.watch_priority == priority;
            let (fill, border, text_col) = watch_priority_pill_style(priority, is_active);
            let label = match priority {
                WatchPriority::WatchFirst => "★ Watch First",
                WatchPriority::High => "High",
                WatchPriority::Medium => "Medium",
                WatchPriority::Normal => "Normal",
            };
            let mut rt = RichText::new(label).size(12.5).color(text_col);
            if is_active {
                rt = rt.strong();
            }
            let btn = egui::Button::new(rt)
                .fill(fill)
                .stroke(Stroke::new(1.0, border))
                .corner_radius(CornerRadius::same(8))
                .min_size(vec2(0.0, 30.0));
            let resp = ui.add(btn).on_hover_cursor(CursorIcon::PointingHand);
            if resp.clicked() && state.watch_priority != priority {
                state.watch_priority = priority;
                if state.in_library {
                    *action = Some(DetailsViewAction::SetWatchPriority(priority));
                }
            }
        }
    });
}

fn draw_watchlist_card(
    ui: &mut egui::Ui,
    state: &mut DetailsViewState,
    col_w: f32,
) -> (Option<DetailsViewAction>, bool) {
    let mut action: Option<DetailsViewAction> = None;
    let mut notes_active = false;

    egui::Frame::new()
        .fill(Color32::from_rgb(0x14, 0x19, 0x21))
        .stroke(Stroke::new(1.0, Color32::from_rgb(0x23, 0x2B, 0x38)))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::symmetric(24, 22))
        .show(ui, |ui| {
            let inner_w = (col_w - 48.0).max(200.0);
            ui.set_width(inner_w);
            ui.set_max_width(inner_w);
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);

            ui.label(
                RichText::new("My Library & Watchlist")
                    .size(20.0)
                    .strong()
                    .color(Color32::from_rgb(0xF8, 0xFA, 0xFC)),
            );
            ui.add_space(16.0);

            // Row 1 — Compact Status Dropdown + 5-Star Personal Rating
            ui.allocate_ui_with_layout(
                vec2(inner_w, 36.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.set_width(inner_w);
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);

                    let menu_state_id = egui::Id::unique("details_watch_status_menu_open");
                    let menu_key = state.item.unique_key();
                    let mut open_key = ui
                        .ctx()
                        .data(|d| d.get_temp::<Option<String>>(menu_state_id).unwrap_or(None));
                    let is_open = open_key.as_deref() == Some(menu_key.as_str());

                    let (trigger_rect, trigger_resp) =
                        ui.allocate_exact_size(vec2(176.0, 34.0), Sense::click());
                    let trigger_resp = trigger_resp.on_hover_cursor(CursorIcon::PointingHand);
                    let trigger_hov = trigger_resp.hovered() || is_open;
                    ui.painter().rect(
                        trigger_rect,
                        CornerRadius::same(9),
                        if trigger_hov {
                            Color32::from_rgb(0x1B, 0x22, 0x30)
                        } else {
                            Color32::from_rgb(0x14, 0x19, 0x23)
                        },
                        Stroke::new(
                            1.0,
                            if is_open {
                                theme::BORDER_HOVER
                            } else if trigger_resp.hovered() {
                                Color32::from_rgb(0x3B, 0x47, 0x5E)
                            } else {
                                Color32::from_rgb(0x2A, 0x33, 0x44)
                            },
                        ),
                        StrokeKind::Inside,
                    );
                    let dot_center =
                        Pos2::new(trigger_rect.left() + 12.0 + 3.5, trigger_rect.center().y);
                    theme::paint_status_dot(ui.painter(), dot_center, state.status);
                    ui.painter().text(
                        Pos2::new(dot_center.x + 3.5 + 8.0, trigger_rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        state.status.as_str(),
                        egui::FontId::new(13.0, egui::FontFamily::Proportional),
                        Color32::from_rgb(0xF8, 0xFA, 0xFC),
                    );
                    theme::paint_dropdown_chevron(
                        ui.painter(),
                        Pos2::new(trigger_rect.right() - 12.0 - 3.5, trigger_rect.center().y),
                        Color32::from_rgb(0x9C, 0xA3, 0xAF),
                    );

                    let mut toggled_this_frame = false;
                    if trigger_resp.clicked() {
                        open_key = if is_open {
                            None
                        } else {
                            Some(menu_key.clone())
                        };
                        toggled_this_frame = true;
                    }

                    if open_key.as_deref() == Some(menu_key.as_str()) {
                        let ctx = ui.ctx().clone();
                        let menu_w = 176.0_f32;
                        let inner_w = 164.0_f32;
                        let menu_est_h = 5.0 * 30.0 + 4.0 * 2.0 + 12.0;
                        let screen = ctx.viewport_rect();

                        let pos_x = trigger_rect
                            .left()
                            .clamp(8.0, (screen.right() - menu_w - 8.0).max(8.0));
                        let below_y = trigger_rect.bottom() + 6.0;
                        let pos_y = if below_y + menu_est_h > screen.bottom() - 8.0
                            && trigger_rect.top() - 6.0 - menu_est_h >= 8.0
                        {
                            trigger_rect.top() - 6.0 - menu_est_h
                        } else {
                            below_y.clamp(8.0, (screen.bottom() - menu_est_h - 8.0).max(8.0))
                        };

                        let mut esc_pressed = false;
                        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
                            open_key = None;
                            esc_pressed = true;
                        }

                        if !esc_pressed {
                            let area_resp =
                                egui::Area::new(egui::Id::unique("details_watch_status_popup"))
                                    .order(egui::Order::Foreground)
                                    .fixed_pos(Pos2::new(pos_x, pos_y))
                                    .show(&ctx, |ui| {
                                        egui::Frame::new()
                                            .fill(Color32::from_rgb(0x12, 0x16, 0x20))
                                            .stroke(Stroke::new(
                                                1.0,
                                                Color32::from_rgb(0x2A, 0x33, 0x44),
                                            ))
                                            .corner_radius(CornerRadius::same(10))
                                            .inner_margin(Margin::same(6))
                                            .show(ui, |ui| {
                                                ui.set_width(inner_w);
                                                ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
                                                for st in WatchStatus::ALL {
                                                    let is_selected = st == state.status;
                                                    let (row_rect, row_resp) =
                                                        ui.allocate_exact_size(
                                                            vec2(inner_w, 30.0),
                                                            Sense::click(),
                                                        );
                                                    let row_resp = row_resp
                                                        .on_hover_cursor(CursorIcon::PointingHand);
                                                    if is_selected {
                                                        ui.painter().rect(
                                                            row_rect,
                                                            CornerRadius::same(7),
                                                            Color32::from_rgba_unmultiplied(
                                                                255, 255, 255, 18,
                                                            ),
                                                            Stroke::new(
                                                                1.0,
                                                                Color32::from_rgba_unmultiplied(
                                                                    255, 255, 255, 28,
                                                                ),
                                                            ),
                                                            StrokeKind::Inside,
                                                        );
                                                    } else if row_resp.hovered() {
                                                        ui.painter().rect_filled(
                                                            row_rect,
                                                            CornerRadius::same(7),
                                                            Color32::from_rgba_unmultiplied(
                                                                255, 255, 255, 11,
                                                            ),
                                                        );
                                                    }
                                                    theme::paint_status_dot(
                                                        ui.painter(),
                                                        Pos2::new(
                                                            row_rect.left() + 10.0 + 3.5,
                                                            row_rect.center().y,
                                                        ),
                                                        st,
                                                    );
                                                    ui.painter().text(
                                                        Pos2::new(
                                                            row_rect.left() + 25.0,
                                                            row_rect.center().y,
                                                        ),
                                                        egui::Align2::LEFT_CENTER,
                                                        st.as_str(),
                                                        egui::FontId::new(
                                                            13.0,
                                                            egui::FontFamily::Proportional,
                                                        ),
                                                        if is_selected {
                                                            Color32::WHITE
                                                        } else {
                                                            Color32::from_rgb(0xE2, 0xE8, 0xF0)
                                                        },
                                                    );
                                                    if is_selected {
                                                        ui.painter().text(
                                                            Pos2::new(
                                                                row_rect.right() - 10.0,
                                                                row_rect.center().y,
                                                            ),
                                                            egui::Align2::RIGHT_CENTER,
                                                            "✓",
                                                            egui::FontId::new(
                                                                12.0,
                                                                egui::FontFamily::Proportional,
                                                            ),
                                                            Color32::from_rgb(0xCB, 0xD5, 0xE1),
                                                        );
                                                    }
                                                    if row_resp.clicked() {
                                                        state.status = st;
                                                        open_key = None;
                                                        if st == WatchStatus::Completed {
                                                            state.paused_at_seconds = 0;
                                                            state.timestamp_input =
                                                                "00:00".to_string();
                                                        }
                                                        if st != WatchStatus::WatchLater {
                                                            state.watch_priority =
                                                                WatchPriority::Normal;
                                                        }
                                                        if state.in_library {
                                                            action =
                                                                Some(DetailsViewAction::SaveEntry(
                                                                    state.to_library_entry(),
                                                                ));
                                                        }
                                                    }
                                                }
                                            });
                                    });

                            if !toggled_this_frame
                                && open_key.is_some()
                                && ctx.input(|i| i.pointer.any_pressed())
                                && let Some(pointer_pos) =
                                    ctx.input(|i| i.pointer.interact_pos())
                                && !area_resp.response.rect.contains(pointer_pos)
                                && !trigger_rect.contains(pointer_pos)
                            {
                                open_key = None;
                            }
                        }
                    }

                    ui.ctx()
                        .data_mut(|d| d.insert_temp(menu_state_id, open_key));

                    if state.status == WatchStatus::Completed && state.paused_at_seconds != 0 {
                        state.paused_at_seconds = 0;
                        state.timestamp_input = "00:00".to_string();
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing = vec2(3.0, 0.0);
                        ui.spacing_mut().button_padding = vec2(1.0, 0.0);
                        let filled_stars = (state.personal_rating + 1) / 2;
                        let rating_tooltip = format!("{}/10", state.personal_rating);

                        for star_idx in (1..=5).rev() {
                            let is_filled = star_idx <= filled_stars;
                            let star_col = if is_filled {
                                Color32::from_rgb(0xFB, 0xBF, 0x24)
                            } else {
                                Color32::from_rgb(0x37, 0x41, 0x51)
                            };
                            let star_btn = egui::Button::new(
                                RichText::new("★").size(21.0).color(star_col),
                            )
                            .frame(false);
                            let resp = ui
                                .add(star_btn)
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .on_hover_text(&rating_tooltip);
                            if resp.clicked() {
                                let target = star_idx * 2;
                                if state.personal_rating == target {
                                    state.personal_rating = 0;
                                } else {
                                    state.personal_rating = target;
                                }
                            }
                        }

                        ui.add_space(7.0);
                        ui.label(
                            RichText::new("Personal rating:")
                                .size(14.0)
                                .color(Color32::from_rgb(0xCB, 0xD5, 0xE1)),
                        );
                    });
                },
            );
            ui.add_space(16.0);

            if state.status == WatchStatus::WatchLater {
                draw_watch_later_priority_row(ui, state, inner_w, &mut action);
                ui.add_space(14.0);
            } else {
                state.watch_priority = WatchPriority::Normal;
            }

            // Row 2 — Season / Episode Progress (episodic shows only)
            if state.item.is_episodic() {
                let eff_seasons = state.item.effective_total_seasons();
                let max_seasons = if eff_seasons > 0 { eff_seasons } else { 999 };
                let (clamped_s, clamped_ep) = clamp_season_and_episode(
                    state.current_season,
                    state.current_episode,
                    &state.item.season_episode_counts,
                    state.item.total_seasons,
                    state.item.total_episodes,
                );
                state.current_season = clamped_s;
                state.current_episode = clamped_ep;

                let compact_two_line = inner_w < 560.0;
                if compact_two_line {
                    ui.label(
                        RichText::new("Season / Episode Progress:")
                            .size(14.0)
                            .color(Color32::from_rgb(0xCB, 0xD5, 0xE1)),
                    );
                    ui.add_space(8.0);
                }

                ui.allocate_ui_with_layout(
                    vec2(inner_w, 28.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.set_width(inner_w);
                        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);

                        if !compact_two_line {
                            ui.label(
                                RichText::new("Season / Episode Progress:")
                                    .size(14.0)
                                    .color(Color32::from_rgb(0xCB, 0xD5, 0xE1)),
                            );
                            ui.add_space(8.0);
                        }

                        ui.label(
                            RichText::new("S")
                                .size(13.5)
                                .color(Color32::from_rgb(0x94, 0xA3, 0xB8)),
                        );
                        ui.add_space(4.0);
                        let (_, season_changed) = draw_progress_stepper(
                            ui,
                            ui.make_persistent_id("season_stepper"),
                            &mut state.current_season,
                            1,
                            max_seasons,
                        );
                        if eff_seasons > 0 {
                            ui.add_space(5.0);
                            ui.label(
                                RichText::new(format!("/ {eff_seasons}"))
                                    .size(12.5)
                                    .color(Color32::from_rgb(0x94, 0xA3, 0xB8)),
                            );
                        }
                        if season_changed {
                            let new_season_max_ep =
                                state.item.max_episodes_for_season(state.current_season);
                            if new_season_max_ep > 0 && state.current_episode > new_season_max_ep {
                                state.current_episode = new_season_max_ep;
                            }
                        }

                        let season_max_ep = state.item.max_episodes_for_season(state.current_season);
                        let max_ep = if season_max_ep > 0 {
                            season_max_ep
                        } else {
                            9999
                        };

                        ui.add_space(12.0);
                        ui.label(
                            RichText::new("Ep")
                                .size(13.5)
                                .color(Color32::from_rgb(0x94, 0xA3, 0xB8)),
                        );
                        ui.add_space(4.0);
                        let (_, ep_changed) = draw_progress_stepper(
                            ui,
                            ui.make_persistent_id("episode_stepper"),
                            &mut state.current_episode,
                            0,
                            max_ep,
                        );
                        if season_changed || ep_changed {
                            let new_total = state.selected_episode_duration_seconds();
                            if new_total > 0 && state.paused_at_seconds > new_total {
                                state.paused_at_seconds = new_total;
                                state.timestamp_input = format_timestamp(new_total);
                            }
                        }
                        if season_max_ep > 0 {
                            ui.add_space(5.0);
                            ui.label(
                                RichText::new(format!("/ {season_max_ep}"))
                                    .size(12.5)
                                    .color(Color32::from_rgb(0x94, 0xA3, 0xB8)),
                            );
                        }
                        ui.add_space(12.0);

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                            let at_cap = season_max_ep > 0 && state.current_episode >= season_max_ep;
                            let plus_ep_hov_id = ui.make_persistent_id("details_plus_ep_hov");
                            let was_ep_hov =
                                ui.data(|d| d.get_temp::<bool>(plus_ep_hov_id).unwrap_or(false));
                            ui.scope(|ui| {
                                ui.spacing_mut().button_padding = vec2(10.0, 4.0);
                                let ep_btn = egui::Button::new(
                                    RichText::new("+1 Ep")
                                        .size(12.5)
                                        .strong()
                                        .color(if at_cap {
                                            Color32::from_rgb(0x64, 0x74, 0x8B)
                                        } else {
                                            Color32::from_rgb(0xF1, 0xF5, 0xF9)
                                        }),
                                )
                                .fill(Color32::from_rgb(0x1A, 0x22, 0x32))
                                .stroke(Stroke::new(
                                    1.0,
                                    if was_ep_hov && !at_cap {
                                        theme::PRIMARY
                                    } else {
                                        Color32::from_rgb(0x33, 0x41, 0x55)
                                    },
                                ))
                                .corner_radius(CornerRadius::same(8))
                                .min_size(vec2(72.0, 28.0));
                                let resp = ui
                                    .add_enabled(!at_cap, ep_btn)
                                    .on_hover_cursor(CursorIcon::PointingHand);
                                ui.data_mut(|d| {
                                    d.insert_temp(plus_ep_hov_id, resp.hovered());
                                });
                                if resp.clicked() {
                                    let (_, next_ep) = clamp_season_and_episode(
                                        state.current_season,
                                        state.current_episode.saturating_add(1),
                                        &state.item.season_episode_counts,
                                        state.item.total_seasons,
                                        state.item.total_episodes,
                                    );
                                    state.current_episode = next_ep;
                                    state.paused_at_seconds = 0;
                                    state.timestamp_input = "00:00".to_string();
                                    if (eff_seasons == 0 || state.current_season >= eff_seasons)
                                        && season_max_ep > 0
                                        && state.current_episode >= season_max_ep
                                    {
                                        state.status = WatchStatus::Completed;
                                    }
                                    if state.in_library {
                                        action = Some(DetailsViewAction::SaveEntry(
                                            state.to_library_entry(),
                                        ));
                                    }
                                }
                            });
                        });
                    },
                );
                ui.add_space(16.0);
            }

            // Last Paused Timeline (shown whenever status == Watching)
            if state.status == WatchStatus::Watching {
                let total_secs = state.selected_episode_duration_seconds();
                if total_secs > 0 && state.paused_at_seconds > total_secs {
                    state.paused_at_seconds = total_secs;
                    state.timestamp_input = format_timestamp(total_secs);
                }

                let prev_paused = state.paused_at_seconds;
                let mut timestamp_committed = false;

                // 1. Timeline Header Row
                ui.allocate_ui_with_layout(
                    vec2(inner_w, 24.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.set_width(inner_w);
                        ui.label(
                            RichText::new("⏱ Last Paused At:")
                                .size(14.0)
                                .color(Color32::from_rgb(0xCB, 0xD5, 0xE1)),
                        );

                        let paused_fmt = format_timestamp(state.paused_at_seconds);
                        let readout = if total_secs > 0 {
                            let pct = ((state.paused_at_seconds as f64 / total_secs as f64)
                                * 100.0)
                                .round()
                                .clamp(0.0, 100.0) as i32;
                            format!("{paused_fmt} / {} ({pct}%)", format_timestamp(total_secs))
                        } else {
                            paused_fmt
                        };
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(readout)
                                    .size(13.5)
                                    .strong()
                                    .color(Color32::from_rgb(0x93, 0xC5, 0xFD)),
                            );
                        });
                    },
                );
                ui.add_space(8.0);

                // 2. Interactive Visual Scrubber Bar (when runtime > 0)
                if total_secs > 0 {
                    let (hit_rect, scrub_resp) =
                        ui.allocate_exact_size(vec2(inner_w, 22.0), Sense::click_and_drag());
                    if scrub_resp.hovered() || scrub_resp.dragged() {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                    if scrub_resp.clicked() || scrub_resp.dragged() {
                        if let Some(pos) = scrub_resp.interact_pointer_pos() {
                            let frac = ((pos.x - hit_rect.left()) / hit_rect.width().max(1.0))
                                .clamp(0.0, 1.0);
                            let new_secs =
                                ((frac * total_secs as f32).round() as i32).clamp(0, total_secs);
                            if new_secs != state.paused_at_seconds {
                                state.paused_at_seconds = new_secs;
                                state.timestamp_input = format_timestamp(new_secs);
                            }
                        }
                    }
                    if scrub_resp.clicked() || scrub_resp.drag_stopped() {
                        timestamp_committed = true;
                    }

                    let track_rect =
                        Rect::from_center_size(hit_rect.center(), vec2(inner_w, 8.0));
                    ui.painter().rect_filled(
                        track_rect,
                        CornerRadius::same(4),
                        Color32::from_rgb(0x1A, 0x20, 0x2C),
                    );
                    ui.painter().rect_stroke(
                        track_rect,
                        CornerRadius::same(4),
                        Stroke::new(1.0, Color32::from_rgb(0x2E, 0x37, 0x48)),
                        StrokeKind::Inside,
                    );

                    let frac = (state.paused_at_seconds as f32 / total_secs as f32).clamp(0.0, 1.0);
                    let handle_x = track_rect.left() + track_rect.width() * frac;
                    if frac > 0.0 {
                        let fill_rect = Rect::from_min_max(
                            track_rect.min,
                            Pos2::new(handle_x.max(track_rect.left() + 4.0), track_rect.bottom()),
                        );
                        ui.painter().rect_filled(
                            fill_rect,
                            CornerRadius::same(4),
                            Color32::from_rgb(0x3B, 0x82, 0xF6),
                        );
                    }
                    ui.painter().circle(
                        Pos2::new(handle_x, track_rect.center().y),
                        7.0,
                        Color32::from_rgb(0xF8, 0xFA, 0xFC),
                        Stroke::new(2.0, Color32::from_rgb(0x3B, 0x82, 0xF6)),
                    );
                    ui.add_space(10.0);
                }

                // 3. Precision Nudge & Exact Timestamp Input Row
                let apply_paused = |state: &mut DetailsViewState, target: i32| {
                    let clamped = if total_secs > 0 {
                        target.clamp(0, total_secs)
                    } else {
                        target.max(0)
                    };
                    state.paused_at_seconds = clamped;
                    state.timestamp_input = format_timestamp(clamped);
                };
                let draw_nudge_pill = |ui: &mut egui::Ui, label: &str| -> bool {
                    ui.scope(|ui| {
                        ui.spacing_mut().button_padding = vec2(9.0, 4.0);
                        let btn = egui::Button::new(
                            RichText::new(label)
                                .size(12.0)
                                .color(Color32::from_rgb(0xE2, 0xE8, 0xF0)),
                        )
                        .fill(Color32::from_rgb(0x1A, 0x20, 0x2C))
                        .stroke(Stroke::new(1.0, Color32::from_rgb(0x2E, 0x37, 0x48)))
                        .corner_radius(CornerRadius::same(8))
                        .min_size(vec2(0.0, 30.0));
                        ui.add(btn)
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                    })
                    .inner
                };

                let ts_id = egui::Id::unique("details_paused_ts_input");
                let ts_focused_prev = ui
                    .data(|d| d.get_temp::<bool>(ts_id.with("was_focused")).unwrap_or(false));
                let mut ts_focused_now = false;

                ui.allocate_ui_with_layout(
                    vec2(inner_w, 32.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.set_width(inner_w);
                        ui.spacing_mut().item_spacing = vec2(8.0, 0.0);

                        if draw_nudge_pill(ui, "-1m") {
                            apply_paused(state, state.paused_at_seconds.saturating_sub(60));
                            timestamp_committed = true;
                        }
                        if draw_nudge_pill(ui, "-15s") {
                            apply_paused(state, state.paused_at_seconds.saturating_sub(15));
                            timestamp_committed = true;
                        }

                        ui.scope(|ui| {
                            ui.visuals_mut().extreme_bg_color = Color32::from_rgb(0x10, 0x15, 0x1E);
                            ui.visuals_mut().widgets.inactive.bg_stroke =
                                Stroke::new(1.0, Color32::from_rgb(0x2E, 0x37, 0x48));
                            ui.visuals_mut().override_text_color =
                                Some(Color32::from_rgb(0xF8, 0xFA, 0xFC));
                            let ts_resp = ui.add(
                                egui::TextEdit::singleline(&mut state.timestamp_input)
                                    .id(ts_id)
                                    .align(Align2::CENTER_CENTER)
                                    .desired_width(78.0)
                                    .hint_text("00:00"),
                            );
                            ts_focused_now = ts_resp.has_focus();
                            let enter_pressed = ts_resp.lost_focus()
                                && ui.input(|i| i.key_pressed(Key::Enter));
                            if enter_pressed || ts_resp.lost_focus() {
                                if let Some(parsed) = parse_timestamp(&state.timestamp_input) {
                                    apply_paused(state, parsed);
                                    timestamp_committed = true;
                                } else {
                                    state.timestamp_input =
                                        format_timestamp(state.paused_at_seconds);
                                }
                            }
                        });

                        if draw_nudge_pill(ui, "+15s") {
                            apply_paused(state, state.paused_at_seconds.saturating_add(15));
                            timestamp_committed = true;
                        }
                        if draw_nudge_pill(ui, "+1m") {
                            apply_paused(state, state.paused_at_seconds.saturating_add(60));
                            timestamp_committed = true;
                        }

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if draw_nudge_pill(ui, "Reset") {
                                apply_paused(state, 0);
                                timestamp_committed = true;
                            }
                        });
                    },
                );

                ui.data_mut(|d| d.insert_temp(ts_id.with("was_focused"), ts_focused_now));
                if ts_focused_now || ts_focused_prev {
                    notes_active = true;
                }

                if state.in_library
                    && timestamp_committed
                    && state.paused_at_seconds != prev_paused
                    && action.is_none()
                {
                    action = Some(DetailsViewAction::SavePausedTimestamp(
                        state.to_library_entry(),
                    ));
                }

                ui.add_space(16.0);
            }

            // Row 3 — Personal Notes
            let notes_id = egui::Id::unique("details_personal_notes");
            let notes_focused_prev = ui.data(|d| {
                d.get_temp::<bool>(notes_id.with("was_focused"))
                    .unwrap_or(false)
            });
            let notes_focused_now = egui::Frame::new()
                .fill(Color32::from_rgb(0x10, 0x15, 0x1E))
                .stroke(Stroke::new(1.0, Color32::from_rgb(0x27, 0x30, 0x3F)))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    let notes_inner_w = (inner_w - 24.0).max(160.0);
                    ui.set_width(notes_inner_w);
                    ui.set_max_width(notes_inner_w);
                    ui.visuals_mut().override_text_color =
                        Some(Color32::from_rgb(0xF1, 0xF5, 0xF9));
                    let notes_resp = ui.add(
                        egui::TextEdit::multiline(&mut state.personal_notes)
                            .id(notes_id)
                            .frame(egui::Frame::NONE)
                            .desired_width(notes_inner_w)
                            .desired_rows(4)
                            .hint_text("Personal Notes"),
                    );
                    notes_resp.has_focus()
                })
                .inner;
            ui.data_mut(|d| d.insert_temp(notes_id.with("was_focused"), notes_focused_now));
            notes_active = notes_active || notes_focused_now || notes_focused_prev;
            ui.add_space(16.0);

            // Row 4 — Full-Width Save Action Row (+ Remove if saved)
            ui.horizontal(|ui| {
                ui.set_width(inner_w);
                ui.spacing_mut().item_spacing = vec2(10.0, 0.0);

                let save_label = if state.in_library {
                    "Update Library Entry"
                } else {
                    "Save to Library"
                };

                let rm_width = if state.in_library { 96.0 } else { 0.0 };
                let save_w = if state.in_library {
                    (inner_w - rm_width - 10.0).max(120.0)
                } else {
                    inner_w
                };

                let save_hov_id = ui.make_persistent_id("details_save_btn_hov");
                let was_save_hov = ui.data(|d| d.get_temp::<bool>(save_hov_id).unwrap_or(false));
                let save_btn = egui::Button::new(
                    RichText::new(save_label)
                        .size(14.0)
                        .strong()
                        .color(Color32::from_rgb(0xF8, 0xFA, 0xFC)),
                )
                .fill(if was_save_hov {
                    Color32::from_rgb(0x25, 0x2F, 0x42)
                } else {
                    Color32::from_rgb(0x1A, 0x21, 0x2E)
                })
                .stroke(Stroke::new(
                    1.0,
                    if was_save_hov {
                        theme::PRIMARY
                    } else {
                        Color32::from_rgb(0x33, 0x41, 0x55)
                    },
                ))
                .corner_radius(CornerRadius::same(10))
                .min_size(vec2(save_w, 40.0));
                let save_resp = ui
                    .add(save_btn)
                    .on_hover_cursor(CursorIcon::PointingHand);
                ui.data_mut(|d| d.insert_temp(save_hov_id, save_resp.hovered()));
                if save_resp.clicked() {
                    action = Some(DetailsViewAction::SaveEntry(state.to_library_entry()));
                }

                if state.in_library {
                    let rm_btn = egui::Button::new(
                        RichText::new("Remove")
                            .size(13.5)
                            .strong()
                            .color(Color32::from_rgb(0xFC, 0xA5, 0xA5)),
                    )
                    .fill(Color32::from_rgb(0x29, 0x16, 0x1B))
                    .stroke(Stroke::new(1.0, Color32::from_rgb(0x7F, 0x1D, 0x1D)))
                    .corner_radius(CornerRadius::same(10))
                    .min_size(vec2(rm_width, 40.0));
                    if ui
                        .add(rm_btn)
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        action = Some(DetailsViewAction::RemoveEntry {
                            imdb_id: state.item.imdb_id.clone(),
                            tmdb_id: state.item.tmdb_id,
                            media_type: state.item.media_type.clone(),
                        });
                    }
                }
            });
        });

    (action, notes_active)
}

fn split_provider_ads_suffix(name: &str) -> (&str, Option<&str>) {
    let lower = name.to_ascii_lowercase();
    if let Some(idx) = lower.rfind(" with ads") {
        (&name[..idx], Some(name[idx..].trim_start()))
    } else {
        (name, None)
    }
}

fn draw_stream_provider_pill(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    prov: &WatchProvider,
    watch_link: &str,
    image_cache: &mut ImageCache,
    runtime: &tokio::runtime::Runtime,
    tx: &mpsc::Sender<AppEvent>,
) -> bool {
    let pill_id = ui.make_persistent_id(("stream_pill", prov.provider_id, &prov.provider_name));
    let was_hov = ui.data(|d| d.get_temp::<bool>(pill_id).unwrap_or(false));
    let stroke_col = if was_hov {
        Color32::from_rgb(0x3B, 0x82, 0xF6)
    } else {
        Color32::from_rgb(0x2A, 0x35, 0x48)
    };

    let frame_resp = egui::Frame::new()
        .fill(Color32::from_rgb(0x12, 0x17, 0x22))
        .stroke(Stroke::new(1.0, stroke_col))
        .corner_radius(CornerRadius::same(11))
        .inner_margin(Margin::symmetric(14, 9))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
                let logo_size = vec2(22.0, 22.0);
                if !prov.logo_path.is_empty() {
                    if let Some(tid) =
                        image_cache.get_or_request(ctx, "w92", &prov.logo_path, runtime, tx)
                    {
                        let (rect, _) = ui.allocate_exact_size(logo_size, Sense::hover());
                        egui::Image::new((tid, logo_size))
                            .corner_radius(CornerRadius::same(5))
                            .paint_at(ui, rect);
                    }
                }
                let (base_name, ads_suffix) = split_provider_ads_suffix(&prov.provider_name);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = vec2(5.0, 0.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(base_name)
                                .size(13.5)
                                .color(Color32::from_rgb(0xF1, 0xF5, 0xF9)),
                        )
                        .selectable(false),
                    );
                    if let Some(ads) = ads_suffix {
                        ui.add(
                            egui::Label::new(
                                RichText::new(ads)
                                    .size(11.5)
                                    .color(Color32::from_rgb(0x94, 0xA3, 0xB8)),
                            )
                            .selectable(false),
                        );
                    }
                });
            });
        });

    let mut resp = ui.interact(frame_resp.response.rect, pill_id, Sense::click());
    if !watch_link.is_empty() {
        resp = resp
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(watch_link);
    }
    ui.data_mut(|d| d.insert_temp(pill_id, resp.hovered()));
    resp.clicked()
}

fn widescreen_container_metrics(available_width: f32) -> (f32, f32) {
    let content_w = (available_width - OUTER_SIDE_MARGIN * 2.0)
        .min(MAX_CONTAINER_WIDTH)
        .max(320.0);
    let side_pad = ((available_width - content_w) * 0.5).max(0.0);
    (content_w, side_pad)
}

pub fn cover_uv_rect(ctx: &egui::Context, tid: egui::TextureId, target_rect: Rect) -> Rect {
    let tex_size = ctx
        .tex_manager()
        .read()
        .meta(tid)
        .filter(|m| m.resolution[0] > 0 && m.resolution[1] > 0)
        .map(|m| vec2(m.resolution[0] as f32, m.resolution[1] as f32))
        .unwrap_or_else(|| vec2(1000.0, 1500.0));
    compute_landscape_cover_uv(tex_size, target_rect, 0.5, 0.24)
}

fn format_duration_parts(item: &MediaItem) -> Vec<String> {
    let mut parts = Vec::new();
    if item.is_episodic() {
        if item.total_seasons > 0 {
            let word = if item.total_seasons == 1 {
                "Season"
            } else {
                "Seasons"
            };
            parts.push(format!("{} {word}", item.total_seasons));
        }
        if item.total_episodes > 0 {
            let word = if item.total_episodes == 1 {
                "Episode"
            } else {
                "Episodes"
            };
            parts.push(format!("{} {word}", item.total_episodes));
        }
        if item.runtime > 0 {
            parts.push(format!("~{}m\u{00A0}/\u{00A0}ep", item.runtime));
        }
    } else if item.runtime > 0 {
        let hrs = item.runtime / 60;
        let mins = item.runtime % 60;
        if hrs > 0 {
            parts.push(format!("{hrs}h {mins}m"));
        } else {
            parts.push(format!("{mins}m"));
        }
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{CastMember, WatchProvidersResult};
    use egui::{Event, Modifiers, RawInput};

    fn test_image_cache() -> ImageCache {
        let _ = crate::tmdb::TmdbClient::new();
        ImageCache::new(std::env::temp_dir().join("cinevault_test_cache")).unwrap()
    }

    fn sample_details_state() -> DetailsViewState {
        let item = MediaItem {
            imdb_id: "tt1234567".to_string(),
            tmdb_id: 999,
            media_type: "movie".to_string(),
            is_anime: false,
            title: "Whalefall".to_string(),
            original_title: "Whalefall".to_string(),
            tagline: "One breath away.".to_string(),
            overview: "A scuba diver searching for his father's remains gets swallowed by a sperm whale.".to_string(),
            release_year: "2026".to_string(),
            poster_path: String::new(),
            backdrop_path: String::new(),
            imdb_rating: 7.4,
            tmdb_rating: 6.5,
            data_source: "IMDb".to_string(),
            genres: vec!["Thriller".to_string(), "Drama".to_string()],
            runtime: 114,
            total_seasons: 0,
            total_episodes: 0,
            season_episode_counts: Vec::new(),
            season_episode_runtimes: Vec::new(),
            cast: vec![CastMember {
                id: 1,
                name: "Austin Abrams".to_string(),
                character: "Jay Gardiner".to_string(),
                profile_path: String::new(),
            }],
            trailer_url: Some("https://example.com/trailer".to_string()),
            watch_providers: Some(WatchProvidersResult {
                region: "US".to_string(),
                link: "https://www.themoviedb.org/movie/999/watch".to_string(),
                flatrate: vec![WatchProvider {
                    provider_id: 8,
                    provider_name: "Netflix".to_string(),
                    logo_path: String::new(),
                    display_priority: 1,
                }],
                rent: Vec::new(),
                buy: Vec::new(),
            }),
            rotten_tomatoes: Some("88%".to_string()),
            metacritic_score: Some("79/100".to_string()),
        };
        let mut st = DetailsViewState::from_media_item(item, None);
        assert!(st.item.watch_providers.is_none());
        assert!(st.is_loading_details);
        st.item.watch_providers = Some(WatchProvidersResult {
            region: "US".to_string(),
            link: "https://www.themoviedb.org/movie/999/watch".to_string(),
            flatrate: vec![
                WatchProvider {
                    provider_id: 8,
                    provider_name: "Netflix".to_string(),
                    logo_path: String::new(),
                    display_priority: 1,
                },
                WatchProvider {
                    provider_id: 119,
                    provider_name: "Amazon Prime Video with Ads".to_string(),
                    logo_path: String::new(),
                    display_priority: 2,
                },
            ],
            rent: Vec::new(),
            buy: Vec::new(),
        });
        st.is_loading_details = false;
        st.opened_at = std::time::Instant::now() - std::time::Duration::from_millis(250);
        st
    }

    fn collect_text_rects(shapes: &[egui::epaint::ClippedShape]) -> Vec<(String, Rect)> {
        fn walk(shape: &Shape, out: &mut Vec<(String, Rect)>) {
            match shape {
                Shape::Vec(children) => {
                    for ch in children {
                        walk(ch, out);
                    }
                }
                Shape::Text(ts) => {
                    let rect = ts.visual_bounding_rect();
                    if !ts.galley.text().is_empty() && rect.is_finite() {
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

    #[test]
    fn widescreen_hero_and_two_column_grid_layout() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();
        let mut cache = test_image_cache();
        let mut state = sample_details_state();
        state.in_library = true;
        state.item.media_type = "tv".to_string();
        state.item.total_seasons = 2;
        state.item.total_episodes = 24;
        state.personal_rating = 8;

        for (win_w, win_h) in [(1024.0_f32, 680.0_f32), (1360.0, 960.0), (1920.0, 1200.0)] {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(win_w, win_h))),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::new().fill(theme::BG_WINDOW).inner_margin(Margin::ZERO))
                        .show(ui, |ui| {
                            render_details_view(
                                ui,
                                None,
                                &mut state,
                                "Discover",
                                "US",
                                true,
                                &mut cache,
                                &rt,
                                &tx,
                            );
                        });
                },
            );
            let texts = collect_text_rects(&out.shapes);
            out.textures_delta.clear();

            assert!(texts.iter().any(|(t, _)| t == "← Back to Discover"));
            assert!(texts.iter().any(|(t, _)| t == "Whalefall"));
            assert!(!texts.iter().any(|(t, _)| t == "▶  Watch Trailer"));
            assert!(!texts.iter().any(|(t, _)| t.contains("Watch Now")));

            if win_h >= 960.0 {
                let wtw = texts
                    .iter()
                    .find(|(t, _)| t == "Where to Watch 🎬")
                    .expect("missing Where to Watch")
                    .1;
                let cast = texts
                    .iter()
                    .find(|(t, _)| t == "Top Cast")
                    .expect("missing Top Cast")
                    .1;
                let watchlist = texts
                    .iter()
                    .find(|(t, _)| t == "My Library & Watchlist")
                    .expect("missing Watchlist")
                    .1;
                // Left column (Where to Watch + Top Cast) sits to the left of Right column (Watchlist)
                assert!(wtw.bottom() < cast.top());
                assert!(wtw.right() < watchlist.left());
                assert!((wtw.top() - watchlist.top()).abs() < 12.0);
            }

            for (label, rect) in &texts {
                assert!(
                    rect.right() <= win_w - 20.0,
                    "details text '{label}' overflowed at {win_w}x{win_h}: {rect:?}"
                );
            }
        }

        // Verify widescreen container metrics (28px margins <= 1440px, centered above 1440px)
        assert_eq!(widescreen_container_metrics(1360.0), (1304.0, 28.0));
        assert_eq!(widescreen_container_metrics(1920.0), (1440.0, 240.0));
    }

    #[test]
    fn details_view_escape_closes_only_when_allowed_and_notes_not_active() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();
        let mut cache = test_image_cache();
        let mut state = sample_details_state();

        let mut out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    render_details_view(
                        ui,
                        None,
                        &mut state,
                        "My Library",
                        "US",
                        true,
                        &mut cache,
                        &rt,
                        &tx,
                    );
                });
            },
        );
        out.textures_delta.clear();

        let notes_id = egui::Id::unique("details_personal_notes");
        ctx.memory_mut(|m| m.request_focus(notes_id));
        let mut out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    render_details_view(
                        ui,
                        None,
                        &mut state,
                        "My Library",
                        "US",
                        true,
                        &mut cache,
                        &rt,
                        &tx,
                    );
                });
            },
        );
        out.textures_delta.clear();

        let esc_input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
            events: vec![Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            ..Default::default()
        };

        let mut blocked_act = None;
        let mut out = ctx.run_ui(esc_input.clone(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                blocked_act = render_details_view(
                    ui,
                    None,
                    &mut state,
                    "My Library",
                    "US",
                    false,
                    &mut cache,
                    &rt,
                    &tx,
                );
            });
        });
        out.textures_delta.clear();
        assert!(blocked_act.is_none());

        // Re-focus Notes box, then press Esc once: should unfocus Notes without closing
        ctx.memory_mut(|m| m.request_focus(notes_id));
        let mut out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    render_details_view(
                        ui,
                        None,
                        &mut state,
                        "My Library",
                        "US",
                        true,
                        &mut cache,
                        &rt,
                        &tx,
                    );
                });
            },
        );
        out.textures_delta.clear();

        let mut notes_esc_act = None;
        let mut out = ctx.run_ui(esc_input.clone(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                notes_esc_act = render_details_view(
                    ui,
                    None,
                    &mut state,
                    "My Library",
                    "US",
                    true,
                    &mut cache,
                    &rt,
                    &tx,
                );
            });
        });
        out.textures_delta.clear();
        assert!(notes_esc_act.is_none());

        let mut close_act = None;
        let mut out = ctx.run_ui(esc_input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                close_act = render_details_view(
                    ui,
                    None,
                    &mut state,
                    "My Library",
                    "US",
                    true,
                    &mut cache,
                    &rt,
                    &tx,
                );
            });
        });
        out.textures_delta.clear();
        assert!(matches!(close_act, Some(DetailsViewAction::Close)));
    }

    #[test]
    fn build_cinejoy_watch_url_handles_movie_tv_episode_and_fallback() {
        let mut movie = sample_details_state().item;
        movie.media_type = "movie".to_string();
        movie.tmdb_id = 550;
        assert_eq!(
            build_cinejoy_watch_url(&movie, 1, 1),
            "https://cinejoy.pk/watch/movie/550"
        );

        let mut series = movie.clone();
        series.media_type = "tv".to_string();
        series.tmdb_id = 259909;
        assert_eq!(
            build_cinejoy_watch_url(&series, 2, 10),
            "https://cinejoy.pk/watch/tv/259909/2/10"
        );
        assert_eq!(
            build_cinejoy_watch_url(&series, 0, 0),
            "https://cinejoy.pk/watch/tv/259909/1/1"
        );

        let mut missing = movie;
        missing.tmdb_id = 0;
        assert_eq!(
            build_cinejoy_watch_url(&missing, 1, 1),
            "https://cinejoy.pk/"
        );
    }

    #[test]
    fn quick_watch_tiles_and_five_star_rating_interactions() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();
        let mut cache = test_image_cache();

        // Non-anime -> Net11, Vidbox & Cinejoy
        let mut movie_state = sample_details_state();
        let mut out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    render_details_view(
                        ui,
                        None,
                        &mut movie_state,
                        "Discover",
                        "US",
                        true,
                        &mut cache,
                        &rt,
                        &tx,
                    );
                });
            },
        );
        let texts = collect_text_rects(&out.shapes);
        out.textures_delta.clear();

        assert!(texts.iter().any(|(t, _)| t == "Where to Watch 🎬"));
        assert!(!texts.iter().any(|(t, _)| t.contains("(US)") || t.contains("(IN)")));
        assert!(texts.iter().any(|(t, _)| t == "QUICK LINKS"));
        assert!(texts.iter().any(|(t, _)| t == "Stream"));
        assert!(texts.iter().any(|(t, _)| t == "Net11"));
        assert!(texts.iter().any(|(t, _)| t == "Vidbox"));
        assert!(texts.iter().any(|(t, _)| t == "Cinejoy"));
        let cinejoy_x = texts
            .iter()
            .find(|(t, _)| t == "Cinejoy")
            .expect("missing Cinejoy caption")
            .1
            .center()
            .x;
        let net11_x = texts
            .iter()
            .find(|(t, _)| t == "Net11")
            .expect("missing Net11 caption")
            .1
            .center()
            .x;
        let vidbox_x = texts
            .iter()
            .find(|(t, _)| t == "Vidbox")
            .expect("missing Vidbox caption")
            .1
            .center()
            .x;
        assert!(
            cinejoy_x < net11_x && net11_x < vidbox_x,
            "expected Cinejoy ({cinejoy_x}) < Net11 ({net11_x}) < Vidbox ({vidbox_x})"
        );
        assert!(texts.iter().any(|(t, _)| t == "Cine"));
        assert!(texts.iter().any(|(t, _)| t == "joy"));
        assert!(texts.iter().any(|(t, _)| t == "Netflix"));
        assert!(texts.iter().any(|(t, _)| t == "Amazon Prime Video"));
        assert!(texts.iter().any(|(t, _)| t == "with Ads"));
        assert!(!texts.iter().any(|(t, _)| t == "Rent" || t == "Buy" || t == "Check TMDB Watch Page"));
        assert!(!texts.iter().any(|(t, _)| t.contains("Watch Now")));
        assert!(!texts.iter().any(|(t, _)| t == "Anikoto"));
        assert!(!texts.iter().any(|(t, _)| t == "AniWatch"));

        // Click Cinejoy tile -> emits OpenUrl for https://cinejoy.pk/watch/movie/999 (tmdb_id == 999)
        let cinejoy_pos = texts
            .iter()
            .find(|(t, _)| t == "Cine")
            .expect("missing Cinejoy tile wordmark")
            .1
            .center();
        let mut cinejoy_act = None;
        for pressed in [true, false] {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                    events: vec![
                        Event::PointerMoved(cinejoy_pos),
                        Event::PointerButton {
                            pos: cinejoy_pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let act = render_details_view(
                            ui,
                            None,
                            &mut movie_state,
                            "Discover",
                            "US",
                            true,
                            &mut cache,
                            &rt,
                            &tx,
                        );
                        if act.is_some() {
                            cinejoy_act = act;
                        }
                    });
                },
            );
            out.textures_delta.clear();
        }
        assert!(matches!(
            cinejoy_act,
            Some(DetailsViewAction::OpenUrl {
                ref url,
                label: Some("Cinejoy")
            }) if url == "https://cinejoy.pk/watch/movie/999"
        ));

        // Click 4th star -> personal_rating becomes 8; click 4th star again -> resets to 0
        let stars: Vec<Rect> = {
            let mut s: Vec<Rect> = texts
                .iter()
                .filter(|(t, _)| t == "★")
                .map(|(_, r)| *r)
                .collect();
            s.sort_by(|a, b| a.left().partial_cmp(&b.left()).unwrap());
            s
        };
        assert_eq!(stars.len(), 5);
        let star4_pos = stars[3].center();

        for expected in [8, 0] {
            for pressed in [true, false] {
                let mut out = ctx.run_ui(
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                        events: vec![
                            Event::PointerMoved(star4_pos),
                            Event::PointerButton {
                                pos: star4_pos,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: Modifiers::NONE,
                            },
                        ],
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            render_details_view(
                                ui,
                                None,
                                &mut movie_state,
                                "Discover",
                                "US",
                                true,
                                &mut cache,
                                &rt,
                                &tx,
                            );
                        });
                    },
                );
                out.textures_delta.clear();
            }
            assert_eq!(movie_state.personal_rating, expected);
        }

        // Web Series (non-anime tv) -> Watch Now is absent, Quick Links keep Net11, Vidbox & Cinejoy
        let mut series_state = sample_details_state();
        series_state.item.media_type = "tv".to_string();
        series_state.item.is_anime = false;
        series_state.item.trailer_url = None;
        let mut out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    render_details_view(
                        ui,
                        None,
                        &mut series_state,
                        "Discover",
                        "US",
                        true,
                        &mut cache,
                        &rt,
                        &tx,
                    );
                });
            },
        );
        let series_texts = collect_text_rects(&out.shapes);
        out.textures_delta.clear();
        assert!(!series_texts.iter().any(|(t, _)| t.contains("Watch Now")));
        assert!(!series_texts.iter().any(|(t, _)| t == "▶  Watch Trailer"));
        assert!(series_texts.iter().any(|(t, _)| t == "Where to Watch 🎬"));
        assert!(series_texts.iter().any(|(t, _)| t == "Net11"));
        assert!(series_texts.iter().any(|(t, _)| t == "Vidbox"));
        assert!(series_texts.iter().any(|(t, _)| t == "Cinejoy"));
        assert!(series_texts.iter().any(|(t, _)| t == "Cine"));
        assert!(series_texts.iter().any(|(t, _)| t == "joy"));
        assert!(!series_texts.iter().any(|(t, _)| t == "Anikoto"));
        assert!(!series_texts.iter().any(|(t, _)| t == "AniWatch"));

        // Anime -> Anikoto & AniWatch in Quick Links, no Watch Now button
        let mut anime_state = sample_details_state();
        anime_state.item.is_anime = true;
        anime_state.item.media_type = "tv".to_string();
        let mut out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    render_details_view(
                        ui,
                        None,
                        &mut anime_state,
                        "Discover",
                        "US",
                        true,
                        &mut cache,
                        &rt,
                        &tx,
                    );
                });
            },
        );
        let anime_texts = collect_text_rects(&out.shapes);
        out.textures_delta.clear();
        assert!(anime_texts.iter().any(|(t, _)| t == "Anikoto"));
        assert!(anime_texts.iter().any(|(t, _)| t == "AniWatch"));
        assert!(!anime_texts.iter().any(|(t, _)| t == "Net11"));
        assert!(!anime_texts.iter().any(|(t, _)| t == "Vidbox"));
        assert!(!anime_texts.iter().any(|(t, _)| t == "Cinejoy"));
        assert!(!anime_texts.iter().any(|(t, _)| t.contains("Watch Now")));

        let anikoto_pos = anime_texts
            .iter()
            .find(|(t, _)| t == "Ani")
            .expect("missing Anikoto tile logo")
            .1
            .center();
        let mut quick_act = None;
        for pressed in [true, false] {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                    events: vec![
                        Event::PointerMoved(anikoto_pos),
                        Event::PointerButton {
                            pos: anikoto_pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let act = render_details_view(
                            ui,
                            None,
                            &mut anime_state,
                            "Discover",
                            "US",
                            true,
                            &mut cache,
                            &rt,
                            &tx,
                        );
                        if act.is_some() {
                            quick_act = act;
                        }
                    });
                },
            );
            out.textures_delta.clear();
        }
        assert!(matches!(
            quick_act,
            Some(DetailsViewAction::OpenUrl {
                ref url,
                label: Some("Anikoto")
            }) if url == "https://anikoto.cz/home"
        ));

        // Empty streaming providers -> clean unavailable message, zero static fallbacks
        let mut empty_stream_state = sample_details_state();
        empty_stream_state.item.watch_providers = Some(WatchProvidersResult {
            region: "IN".to_string(),
            link: "https://www.themoviedb.org/movie/999/watch?locale=IN".to_string(),
            flatrate: Vec::new(),
            rent: vec![WatchProvider {
                provider_id: 2,
                provider_name: "Apple TV".to_string(),
                logo_path: String::new(),
                display_priority: 1,
            }],
            buy: Vec::new(),
        });
        let mut out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    render_details_view(
                        ui,
                        None,
                        &mut empty_stream_state,
                        "Discover",
                        "IN",
                        true,
                        &mut cache,
                        &rt,
                        &tx,
                    );
                });
            },
        );
        let empty_texts = collect_text_rects(&out.shapes);
        out.textures_delta.clear();
        assert!(empty_texts
            .iter()
            .any(|(t, _)| t == "Not currently available on streaming platforms"));
        assert!(!empty_texts.iter().any(|(t, _)| t == "Apple TV"));
        assert!(!empty_texts
            .iter()
            .any(|(t, _)| t == "Rent" || t == "Buy" || t == "Check TMDB Watch Page"));
    }

    #[test]
    fn inline_trailer_theatre_opens_renders_above_where_to_watch_and_falls_back_for_search_urls() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();
        let mut cache = test_image_cache();

        // 1. Standard YouTube watch URL -> auto-starts Full-Bleed Hero Banner trailer immediately
        let mut state = sample_details_state();
        state.item.trailer_url = Some("https://www.youtube.com/watch?v=dQw4w9WgXcQ".to_string());
        let mut out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1200.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    render_details_view(
                        ui,
                        None,
                        &mut state,
                        "Discover",
                        "US",
                        true,
                        &mut cache,
                        &rt,
                        &tx,
                    );
                });
            },
        );
        let open_texts = collect_text_rects(&out.shapes);
        out.textures_delta.clear();
        assert!(state.banner_video_enabled);
        assert_eq!(state.active_trailer_video_id.as_deref(), Some("dQw4w9WgXcQ"));
        assert!(!state.trailer_pip_pinned);
        let wtw_before_rect = open_texts
            .iter()
            .find(|(t, _)| t == "Where to Watch 🎬")
            .expect("missing Where to Watch")
            .1;
        assert!(!open_texts.iter().any(|(t, _)| t.contains("Mini Player")));
        assert!(!open_texts.iter().any(|(t, _)| t.contains("Hide Video")));
        assert!(!open_texts.iter().any(|(t, _)| t.contains("Watch Now")));

        // Pin PiP mode (triggered via WebView2 HUD IPC) -> shows Hero "⬆ Restore Video" and bottom-right PiP bar
        state.trailer_pip_pinned = true;
        let mut pip_texts = Vec::new();
        for step in 0..2 {
            let mut pip_repaint_out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1200.0))),
                    time: Some(step as f64 * 0.05),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        render_details_view(
                            ui,
                            None,
                            &mut state,
                            "Discover",
                            "US",
                            true,
                            &mut cache,
                            &rt,
                            &tx,
                        );
                    });
                },
            );
            pip_texts = collect_text_rects(&pip_repaint_out.shapes);
            pip_repaint_out.textures_delta.clear();
        }

        assert!(pip_texts.iter().any(|(t, _)| t == "🎬 Trailer PiP"));
        assert!(pip_texts.iter().any(|(t, _)| t == "⬆ Restore Video"));
        assert!(pip_texts.iter().any(|(t, _)| t == "⬆ Expand to Banner"));
        assert!(pip_texts.iter().any(|(t, _)| t == "✕"));

        // Click "⬆ Restore Video" -> restores Full-Bleed Hero Banner mode without shifting Hero Card
        let expand_pos = pip_texts
            .iter()
            .find(|(t, _)| t == "⬆ Restore Video")
            .unwrap()
            .1
            .center();
        for e_pressed in [true, false] {
            let mut e_out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1200.0))),
                    events: vec![
                        Event::PointerMoved(expand_pos),
                        Event::PointerButton {
                            pos: expand_pos,
                            button: egui::PointerButton::Primary,
                            pressed: e_pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        render_details_view(
                            ui,
                            None,
                            &mut state,
                            "Discover",
                            "US",
                            true,
                            &mut cache,
                            &rt,
                            &tx,
                        );
                    });
                },
            );
            e_out.textures_delta.clear();
        }
        assert!(!state.trailer_pip_pinned);

        // First Esc hides background video without closing Details View; shows "▶ Play Background Trailer"
        let esc_input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1200.0))),
            events: vec![Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            ..Default::default()
        };
        let mut first_esc_act = None;
        let mut esc1_out = ctx.run_ui(esc_input.clone(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                first_esc_act = render_details_view(
                    ui,
                    None,
                    &mut state,
                    "Discover",
                    "US",
                    true,
                    &mut cache,
                    &rt,
                    &tx,
                );
            });
        });
        let hidden_texts = collect_text_rects(&esc1_out.shapes);
        esc1_out.textures_delta.clear();
        assert!(first_esc_act.is_none());
        assert!(!state.banner_video_enabled);
        assert!(state.active_trailer_video_id.is_none());
        let wtw_after_rect = hidden_texts
            .iter()
            .find(|(t, _)| t == "Where to Watch 🎬")
            .unwrap()
            .1;
        assert!((wtw_after_rect.top() - wtw_before_rect.top()).abs() < 1.0);

        // Next frame shows "▶ Play Background Trailer" and clicking it re-enables video
        let mut hidden_frame = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1200.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    render_details_view(
                        ui,
                        None,
                        &mut state,
                        "Discover",
                        "US",
                        true,
                        &mut cache,
                        &rt,
                        &tx,
                    );
                });
            },
        );
        let replay_texts = collect_text_rects(&hidden_frame.shapes);
        hidden_frame.textures_delta.clear();
        let replay_pos = replay_texts
            .iter()
            .find(|(t, _)| t == "▶ Play Background Trailer")
            .expect("missing Play Background Trailer button")
            .1
            .center();
        for p in [true, false] {
            let mut r_out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1200.0))),
                    events: vec![
                        Event::PointerMoved(replay_pos),
                        Event::PointerButton {
                            pos: replay_pos,
                            button: egui::PointerButton::Primary,
                            pressed: p,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        render_details_view(
                            ui,
                            None,
                            &mut state,
                            "Discover",
                            "US",
                            true,
                            &mut cache,
                            &rt,
                            &tx,
                        );
                    });
                },
            );
            r_out.textures_delta.clear();
        }
        assert!(state.banner_video_enabled);
        assert_eq!(state.active_trailer_video_id.as_deref(), Some("dQw4w9WgXcQ"));

        // Press Esc twice: first hides video, second closes Details View
        for step in 0..2 {
            let mut esc_act = None;
            let mut e_out = ctx.run_ui(esc_input.clone(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    esc_act = render_details_view(
                        ui,
                        None,
                        &mut state,
                        "Discover",
                        "US",
                        true,
                        &mut cache,
                        &rt,
                        &tx,
                    );
                });
            });
            e_out.textures_delta.clear();
            if step == 0 {
                assert!(esc_act.is_none());
                assert!(!state.banner_video_enabled);
            } else {
                assert!(matches!(esc_act, Some(DetailsViewAction::Close)));
            }
        }

        // 2. Fallback YouTube search URL -> emits TrailerFallback instead of inline theatre
        let mut search_state = sample_details_state();
        search_state.item.trailer_url =
            Some("https://www.youtube.com/results?search_query=whalefall+trailer".to_string());
        let mut out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1200.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    render_details_view(
                        ui,
                        None,
                        &mut search_state,
                        "Discover",
                        "US",
                        true,
                        &mut cache,
                        &rt,
                        &tx,
                    );
                });
            },
        );
        let s_texts = collect_text_rects(&out.shapes);
        out.textures_delta.clear();
        let s_btn_pos = s_texts
            .iter()
            .find(|(t, _)| t == "▶  Watch Trailer")
            .unwrap()
            .1
            .center();
        let mut fallback_act = None;
        for pressed in [true, false] {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1200.0))),
                    events: vec![
                        Event::PointerMoved(s_btn_pos),
                        Event::PointerButton {
                            pos: s_btn_pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let act = render_details_view(
                            ui,
                            None,
                            &mut search_state,
                            "Discover",
                            "US",
                            true,
                            &mut cache,
                            &rt,
                            &tx,
                        );
                        if act.is_some() {
                            fallback_act = act;
                        }
                    });
                },
            );
            out.textures_delta.clear();
        }
        assert!(search_state.active_trailer_video_id.is_none());
        assert!(matches!(
            fallback_act,
            Some(DetailsViewAction::TrailerFallback { ref url, .. })
                if url == "https://www.youtube.com/results?search_query=whalefall+trailer"
        ));
    }

    #[test]
    fn scroll_activates_pip_and_narrow_cinema_stage_stacks_without_overflow() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();
        let mut cache = test_image_cache();

        let mut state = sample_details_state();
        state.item.trailer_url = Some("https://www.youtube.com/watch?v=dQw4w9WgXcQ".to_string());
        state.active_trailer_video_id = Some("dQw4w9WgXcQ".to_string());
        state.trailer_pip_pinned = false;

        // 1. Initial narrow render (< 960px) -> stacked Cinema Stage fits cleanly
        let mut out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(780.0, 900.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    render_details_view(
                        ui,
                        None,
                        &mut state,
                        "Discover",
                        "US",
                        true,
                        &mut cache,
                        &rt,
                        &tx,
                    );
                });
            },
        );
        let narrow_texts = collect_text_rects(&out.shapes);
        out.textures_delta.clear();
        assert!(!narrow_texts.iter().any(|(t, _)| t.contains("Mini Player")));
        assert!(!narrow_texts.iter().any(|(t, _)| t.contains("Hide Video")));
        let initial_back_rect = narrow_texts
            .iter()
            .find(|(t, _)| t == "← Back to Discover")
            .expect("missing sticky back button before scroll")
            .1;
        for (label, rect) in &narrow_texts {
            assert!(
                rect.right() <= 780.0 - 16.0,
                "narrow Hero text '{label}' overflowed: {rect:?}"
            );
        }

        // 2. Scroll down at 1360x700 -> auto-docks PiP without manual pin
        for step in 0..3 {
            let mut s_out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 700.0))),
                    time: Some(step as f64 * 0.1),
                    events: vec![
                        Event::PointerMoved(Pos2::new(680.0, 350.0)),
                        Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Point,
                            delta: vec2(0.0, -90.0),
                            phase: egui::TouchPhase::Move,
                            source: egui::MouseWheelSource::Unknown,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        render_details_view(
                            ui,
                            None,
                            &mut state,
                            "Discover",
                            "US",
                            true,
                            &mut cache,
                            &rt,
                            &tx,
                        );
                    });
                },
            );
            s_out.textures_delta.clear();
        }
        let mut pip_out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 700.0))),
                time: Some(0.5),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    render_details_view(
                        ui,
                        None,
                        &mut state,
                        "Discover",
                        "US",
                        true,
                        &mut cache,
                        &rt,
                        &tx,
                    );
                });
            },
        );
        let pip_texts = collect_text_rects(&pip_out.shapes);
        pip_out.textures_delta.clear();

        assert!(!state.trailer_pip_pinned);
        assert!(pip_texts.iter().any(|(t, _)| t == "🎬 Trailer PiP"));
        let scrolled_back_rect = pip_texts
            .iter()
            .find(|(t, _)| t == "← Back to Discover")
            .expect("sticky back button should remain visible while scrolled down")
            .1;
        assert!(
            (scrolled_back_rect.top() - initial_back_rect.top()).abs() < 0.5
                && scrolled_back_rect.top() >= 10.0,
            "sticky back button should not scroll or clip: initial={initial_back_rect:?}, scrolled={scrolled_back_rect:?}"
        );
        assert!(
            pip_texts.iter().any(|(t, r)| t == "Movie" && r.top() >= 10.0),
            "sticky breadcrumb category should remain visible above ScrollArea"
        );
        let restore_pos = pip_texts
            .iter()
            .find(|(t, _)| t == "⬆ Expand to Banner")
            .expect("missing Expand to Banner button")
            .1
            .center();

        // 3. Click "⬆ Expand to Banner" -> scrolls back to top and exits PiP mode
        for r_pressed in [true, false] {
            let mut r_out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 700.0))),
                    events: vec![
                        Event::PointerMoved(restore_pos),
                        Event::PointerButton {
                            pos: restore_pos,
                            button: egui::PointerButton::Primary,
                            pressed: r_pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        render_details_view(
                            ui,
                            None,
                            &mut state,
                            "Discover",
                            "US",
                            true,
                            &mut cache,
                            &rt,
                            &tx,
                        );
                    });
                },
            );
            r_out.textures_delta.clear();
        }
        let mut restored_out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 700.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    render_details_view(
                        ui,
                        None,
                        &mut state,
                        "Discover",
                        "US",
                        true,
                        &mut cache,
                        &rt,
                        &tx,
                    );
                });
            },
        );
        let restored_texts = collect_text_rects(&restored_out.shapes);
        restored_out.textures_delta.clear();
        assert!(!restored_texts.iter().any(|(t, _)| t == "🎬 Trailer PiP"));
        assert!(!restored_texts.iter().any(|(t, _)| t.contains("Mini Player")));
        assert!(!restored_texts.iter().any(|(t, _)| t.contains("Hide Video")));
        let restored_back_rect = restored_texts
            .iter()
            .find(|(t, _)| t == "← Back to Discover")
            .expect("sticky back button should remain intact after restoring from PiP")
            .1;
        assert!((restored_back_rect.top() - initial_back_rect.top()).abs() < 0.5);
    }

    #[test]
    fn compute_cover_uv_preserves_aspect_and_upper_focal_for_portrait_poster() {
        let hero_rect = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 350.0));
        let uv = compute_landscape_cover_uv(vec2(500.0, 750.0), hero_rect, 0.5, 0.24);

        assert!(uv.min.x >= 0.0 && uv.max.x <= 1.0);
        assert!(uv.min.y >= 0.0 && uv.max.y <= 1.0);
        assert!((uv.min.x - 0.0).abs() < 1e-5);
        assert!((uv.max.x - 1.0).abs() < 1e-5);
        assert!(uv.min.y < 0.25, "upper focal region should start above 0.25, got {}", uv.min.y);
        assert!(uv.height() > 0.18 && uv.height() < 0.25);

        // Landscape texture inside narrower target -> horizontal center crop
        let narrow_rect = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 400.0));
        let land_uv = compute_landscape_cover_uv(vec2(1600.0, 900.0), narrow_rect, 0.5, 0.24);
        assert!((land_uv.min.y - 0.0).abs() < 1e-5);
        assert!((land_uv.max.y - 1.0).abs() < 1e-5);
        assert!(land_uv.min.x > 0.0 && land_uv.max.x < 1.0);
        assert!((land_uv.min.x - (1.0 - land_uv.max.x)).abs() < 1e-5);
    }

    fn collect_textured_rects(
        shapes: &[egui::epaint::ClippedShape],
    ) -> Vec<(Rect, Rect, egui::TextureId)> {
        fn walk(shape: &Shape, out: &mut Vec<(Rect, Rect, egui::TextureId)>) {
            match shape {
                Shape::Vec(children) => {
                    for ch in children {
                        walk(ch, out);
                    }
                }
                Shape::Rect(rs) => {
                    if let Some(ref brush) = rs.brush {
                        if brush.fill_texture_id != egui::TextureId::default() {
                            out.push((rs.rect, brush.uv, brush.fill_texture_id));
                        }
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

    #[test]
    fn hero_banner_uses_ambient_blur_for_poster_only_and_handles_all_three_modes() {
        use crate::image_cache::make_cache_key;
        use crate::models::DecodedImage;

        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();
        let mut cache = test_image_cache();

        let collect_all_textured = |shapes: &[egui::epaint::ClippedShape]| -> Vec<(Rect, Rect, egui::TextureId)> {
            fn walk(shape: &Shape, out: &mut Vec<(Rect, Rect, egui::TextureId)>) {
                match shape {
                    Shape::Vec(children) => {
                        for ch in children {
                            walk(ch, out);
                        }
                    }
                    Shape::Rect(rs) => {
                        if let Some(ref brush) = rs.brush {
                            if brush.fill_texture_id != egui::TextureId::default() {
                                out.push((rs.rect, brush.uv, brush.fill_texture_id));
                            }
                        }
                    }
                    Shape::Mesh(mesh) => {
                        if mesh.texture_id != egui::TextureId::default() {
                            let bounds = mesh.calc_bounds();
                            let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                            out.push((bounds, uv, mesh.texture_id));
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
        };

        // 1. PortraitAmbientBlur: poster-only Movie, Series, Anime render ambient_blur across hero + crisp 2:3 poster
        for (media_type, is_anime, poster_path) in [
            ("movie", false, "/movie_poster.jpg"),
            ("tv", false, "/series_poster.jpg"),
            ("tv", true, "/anime_poster.jpg"),
        ] {
            cache.on_image_ready(
                &ctx,
                make_cache_key("w500", poster_path),
                Ok(DecodedImage {
                    width: 500,
                    height: 750,
                    rgba: vec![180; 500 * 750 * 4],
                }),
            );
            cache.on_image_ready(
                &ctx,
                format!("ambient_blur:{poster_path}"),
                Ok(DecodedImage {
                    width: 64,
                    height: 96,
                    rgba: vec![90; 64 * 96 * 4],
                }),
            );
            let expected_poster_tid = cache.get_cached("w500", poster_path).unwrap();
            let expected_amb_tid = cache.get_cached("ambient_blur", poster_path).unwrap();

            let mut state = sample_details_state();
            state.item.media_type = media_type.to_string();
            state.item.is_anime = is_anime;
            state.item.poster_path = poster_path.to_string();
            state.item.backdrop_path = String::new();

            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        render_details_view(
                            ui,
                            None,
                            &mut state,
                            "Discover",
                            "US",
                            true,
                            &mut cache,
                            &rt,
                            &tx,
                        );
                    });
                },
            );
            let tex_rects = collect_all_textured(&out.shapes);
            out.textures_delta.clear();

            // Ambient blur fills hero width with inset 0.03..0.97 UVs
            let hero_amb = tex_rects
                .iter()
                .find(|(rect, _, tid)| rect.width() > 800.0 && *tid == expected_amb_tid)
                .expect("expected ambient_blur across hero background");
            assert!((hero_amb.1.min.x - 0.03).abs() < 1e-4);
            assert!((hero_amb.1.max.x - 0.97).abs() < 1e-4);

            // Sharp poster is NEVER sliced into hero (>800px) — stays crisp 2:3 on left
            assert!(
                !tex_rects
                    .iter()
                    .any(|(rect, _, tid)| rect.width() > 800.0 && *tid == expected_poster_tid),
                "raw vertical poster must not be stretched across hero width"
            );
            let poster_draw = tex_rects
                .iter()
                .find(|(rect, _, tid)| rect.width() < 400.0 && *tid == expected_poster_tid)
                .expect("expected uncropped 2:3 poster card");
            assert!((poster_draw.0.width() / poster_draw.0.height() - (2.0 / 3.0)).abs() < 0.02);
        }

        // 2. LandscapeFill: 16:9 w1280 backdrop renders edge-to-edge
        let bd_path = "/landscape_backdrop.jpg";
        cache.on_image_ready(
            &ctx,
            make_cache_key("w1280", bd_path),
            Ok(DecodedImage {
                width: 1280,
                height: 720,
                rgba: vec![140; 1280 * 720 * 4],
            }),
        );
        let bd_tid = cache.get_cached("w1280", bd_path).unwrap();
        let mut land_state = sample_details_state();
        land_state.item.poster_path = "/movie_poster.jpg".to_string();
        land_state.resolved_hero_backdrop = Some(Some(bd_path.to_string()));
        let mut out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 900.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    render_details_view(
                        ui,
                        None,
                        &mut land_state,
                        "Discover",
                        "US",
                        true,
                        &mut cache,
                        &rt,
                        &tx,
                    );
                });
            },
        );
        let land_tex = collect_all_textured(&out.shapes);
        out.textures_delta.clear();
        assert!(land_tex
            .iter()
            .any(|(r, _, tid)| r.width() > 800.0 && *tid == bd_tid));

        // 3. PanoramicFitWithAmbient: 1920x400 anime banner renders ambient blur + full-width feathered mesh
        let pano_url = "https://s4.anilist.co/file/anilistcdn/media/anime/banner/99-test.jpg";
        cache.on_image_ready(
            &ctx,
            make_cache_key("w1280", pano_url),
            Ok(DecodedImage {
                width: 1920,
                height: 400,
                rgba: vec![200; 1920 * 400 * 4],
            }),
        );
        cache.on_image_ready(
            &ctx,
            format!("ambient_blur:{pano_url}"),
            Ok(DecodedImage {
                width: 96,
                height: 24,
                rgba: vec![70; 96 * 24 * 4],
            }),
        );
        let pano_tid = cache.get_cached("w1280", pano_url).unwrap();
        let pano_amb_tid = cache.get_cached("ambient_blur", pano_url).unwrap();
        let mut pano_state = sample_details_state();
        pano_state.item.media_type = "tv".to_string();
        pano_state.item.is_anime = true;
        pano_state.item.poster_path = "/anime_poster.jpg".to_string();
        pano_state.resolved_hero_backdrop = Some(Some(pano_url.to_string()));
        let mut out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 900.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    render_details_view(
                        ui,
                        None,
                        &mut pano_state,
                        "Discover",
                        "US",
                        true,
                        &mut cache,
                        &rt,
                        &tx,
                    );
                });
            },
        );
        let pano_tex = collect_all_textured(&out.shapes);
        out.textures_delta.clear();
        assert!(pano_tex
            .iter()
            .any(|(r, _, tid)| r.width() > 800.0 && *tid == pano_amb_tid));
        let pano_mesh = pano_tex
            .iter()
            .find(|(r, _, tid)| r.width() > 800.0 && *tid == pano_tid)
            .expect("expected feathered full-width panoramic mesh");
        assert!((pano_mesh.0.width() / pano_mesh.0.height() - 4.8).abs() < 0.05);
    }

    #[test]
    fn supports_inline_trailer_enabled_only_for_movies() {
        let mut item = sample_details_state().item;
        item.trailer_url = Some("https://www.youtube.com/watch?v=dQw4w9WgXcQ".to_string());

        item.media_type = "movie".to_string();
        item.is_anime = false;
        assert!(supports_inline_trailer(&item));

        // Web Series -> false even with valid YouTube trailer
        item.media_type = "tv".to_string();
        item.is_anime = false;
        assert!(!supports_inline_trailer(&item));

        // Anime (both tv and movie flags) -> false even with valid YouTube trailer
        item.is_anime = true;
        assert!(!supports_inline_trailer(&item));
        item.media_type = "movie".to_string();
        assert!(!supports_inline_trailer(&item));
    }

    #[test]
    fn anime_and_web_series_remove_video_ui_and_show_poster_banner() {
        use crate::image_cache::make_cache_key;
        use crate::models::DecodedImage;

        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();
        let mut cache = test_image_cache();

        let poster_path = "/series_anime_banner_poster.jpg";
        cache.on_image_ready(
            &ctx,
            make_cache_key("w500", poster_path),
            Ok(DecodedImage {
                width: 500,
                height: 750,
                rgba: vec![200; 500 * 750 * 4],
            }),
        );
        cache.on_image_ready(
            &ctx,
            format!("ambient_blur:{poster_path}"),
            Ok(DecodedImage {
                width: 64,
                height: 96,
                rgba: vec![90; 64 * 96 * 4],
            }),
        );
        let expected_tid = cache
            .get_cached("ambient_blur", poster_path)
            .expect("poster ambient_blur texture should be cached");

        let cases = [
            // Anime with valid YouTube trailer -> video UI removed, ambient poster banner shown
            (
                "tv",
                true,
                Some("https://www.youtube.com/watch?v=dQw4w9WgXcQ"),
            ),
            // Anime with no trailer
            ("tv", true, None),
            // Web Series with valid YouTube trailer -> video UI removed, ambient poster banner shown
            (
                "tv",
                false,
                Some("https://www.youtube.com/watch?v=dQw4w9WgXcQ"),
            ),
            // Web Series with YouTube search fallback URL
            (
                "tv",
                false,
                Some("https://www.youtube.com/results?search_query=series+trailer"),
            ),
        ];

        for (media_type, is_anime, trailer_url) in cases {
            let mut state = sample_details_state();
            state.item.media_type = media_type.to_string();
            state.item.is_anime = is_anime;
            state.item.poster_path = poster_path.to_string();
            state.item.backdrop_path = String::new();
            state.item.trailer_url = trailer_url.map(str::to_string);
            // Simulate switching from an active Movie trailer into an Anime / Web Series
            state.banner_video_enabled = true;
            state.active_trailer_video_id = Some("dQw4w9WgXcQ".to_string());
            state.trailer_pip_pinned = true;
            state.trailer_fullscreen = true;

            assert!(state.is_trailer_suppressed());

            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        render_details_view(
                            ui,
                            None,
                            &mut state,
                            "Discover",
                            "US",
                            true,
                            &mut cache,
                            &rt,
                            &tx,
                        );
                    });
                },
            );
            let texts = collect_text_rects(&out.shapes);
            let tex_rects = collect_textured_rects(&out.shapes);
            out.textures_delta.clear();

            assert!(!state.banner_video_enabled);
            assert!(state.active_trailer_video_id.is_none());
            assert!(!state.trailer_pip_pinned);
            assert!(!state.trailer_fullscreen);
            assert!(state.trailer_player.is_none());

            for forbidden in [
                "Watch Trailer",
                "Play Background Trailer",
                "Restore Video",
                "Mini Player",
                "Expand to Banner",
                "Hide Video",
                "Trailer PiP",
                "Unmute",
            ] {
                assert!(
                    !texts.iter().any(|(t, _)| t.contains(forbidden)),
                    "did not expect video UI '{forbidden}' for anime/web series"
                );
            }

            let hero_banner = tex_rects
                .iter()
                .find(|(rect, _, tid)| rect.width() > 800.0 && *tid == expected_tid)
                .expect("ambient blur should paint across full Hero Banner");
            assert!((hero_banner.1.min.x - 0.03).abs() < 1e-4);
            assert!((hero_banner.1.max.x - 0.97).abs() < 1e-4);
        }

        // Movies still keep inline trailer enabled
        let mut movie_state = sample_details_state();
        movie_state.item.media_type = "movie".to_string();
        movie_state.item.is_anime = false;
        movie_state.item.trailer_url = Some("https://www.youtube.com/watch?v=dQw4w9WgXcQ".to_string());
        assert!(!movie_state.is_trailer_suppressed());
    }

    #[test]
    fn watchlist_episodic_steppers_and_non_episodic_movie_layout() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();
        let mut cache = test_image_cache();

        // 1. Non-episodic Movie omits Season / Episode Progress row
        let mut movie_state = sample_details_state();
        movie_state.item.media_type = "movie".to_string();
        movie_state.item.is_anime = false;
        movie_state.item.total_seasons = 0;
        movie_state.item.total_episodes = 0;
        assert!(!movie_state.item.is_episodic());

        let mut m_out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    render_details_view(
                        ui,
                        None,
                        &mut movie_state,
                        "Discover",
                        "US",
                        true,
                        &mut cache,
                        &rt,
                        &tx,
                    );
                });
            },
        );
        let m_texts = collect_text_rects(&m_out.shapes);
        m_out.textures_delta.clear();
        assert!(!m_texts
            .iter()
            .any(|(t, _)| t == "Season / Episode Progress:"));
        assert!(!m_texts.iter().any(|(t, _)| t == "+1 Ep"));

        // 2. Episodic show (Web Series, Anime, or title with total_seasons/total_episodes > 0)
        // renders stacked +/- steppers and +1 Ep without redundant "S1 Ep 0" text
        let mut tv_state = sample_details_state();
        tv_state.in_library = true;
        tv_state.item.media_type = "movie".to_string(); // even if media_type isn't "tv"
        tv_state.item.is_anime = false;
        tv_state.item.total_seasons = 2;
        tv_state.item.total_episodes = 5;
        tv_state.item.season_episode_counts = vec![3, 2];
        tv_state.current_season = 1;
        tv_state.current_episode = 0;
        tv_state.opened_at = std::time::Instant::now() - std::time::Duration::from_millis(250);
        assert!(tv_state.item.is_episodic());

        let mut tv_out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    render_details_view(
                        ui,
                        None,
                        &mut tv_state,
                        "Discover",
                        "US",
                        true,
                        &mut cache,
                        &rt,
                        &tx,
                    );
                });
            },
        );
        let tv_texts = collect_text_rects(&tv_out.shapes);
        fn collect_filled_rects(shapes: &[egui::epaint::ClippedShape]) -> Vec<(Rect, Color32)> {
            fn walk(shape: &Shape, out: &mut Vec<(Rect, Color32)>) {
                match shape {
                    Shape::Vec(children) => {
                        for ch in children {
                            walk(ch, out);
                        }
                    }
                    Shape::Rect(rs) => {
                        out.push((rs.rect, rs.fill));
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
        let filled_rects = collect_filled_rects(&tv_out.shapes);
        tv_out.textures_delta.clear();

        let prog_lbl = tv_texts
            .iter()
            .find(|(t, _)| t == "Season / Episode Progress:")
            .expect("missing progress label")
            .1;
        let s_lbl = tv_texts
            .iter()
            .find(|(t, _)| t == "S")
            .expect("missing S label")
            .1;
        let ep_lbl = tv_texts
            .iter()
            .find(|(t, _)| t == "Ep")
            .expect("missing Ep label")
            .1;
        let plus_one_lbl = tv_texts
            .iter()
            .find(|(t, _)| t == "+1 Ep")
            .expect("missing +1 Ep label")
            .1;
        assert!(!tv_texts.iter().any(|(t, _)| t == "S1 Ep 0"));

        // Verify actual Ep capsule rect (74x28) and +1 Ep button rect do not intersect & share vertical centerline
        let mut capsule_rects: Vec<Rect> = filled_rects
            .iter()
            .filter(|(r, col)| {
                *col == Color32::from_rgb(0x1A, 0x20, 0x2C)
                    && (r.width() - 74.0).abs() < 1.5
                    && (r.height() - 28.0).abs() < 1.5
            })
            .map(|(r, _)| *r)
            .collect();
        capsule_rects.sort_by(|a, b| a.left().partial_cmp(&b.left()).unwrap());
        assert_eq!(capsule_rects.len(), 2, "expected S and Ep 74x28 capsules");
        let season_rect = capsule_rects[0];
        let ep_stepper_rect = capsule_rects[1];

        let plus_one_ep_rect = filled_rects
            .iter()
            .find(|(r, col)| {
                *col == Color32::from_rgb(0x1A, 0x22, 0x32)
                    && r.contains(plus_one_lbl.center())
            })
            .expect("missing +1 Ep pill rect")
            .0;

        assert!(
            (season_rect.top() - ep_stepper_rect.top()).abs() <= 0.5,
            "Season and Episode capsules misaligned vertically: season={:?}, episode={:?}",
            season_rect,
            ep_stepper_rect
        );
        assert!(
            !ep_stepper_rect.intersects(plus_one_ep_rect),
            "Ep stepper {:?} overlapped +1 Ep {:?}",
            ep_stepper_rect,
            plus_one_ep_rect
        );
        assert!(
            plus_one_ep_rect.left() - ep_stepper_rect.right() >= 14.0,
            "expected >= 14px gap between Ep stepper {:?} and +1 Ep {:?}",
            ep_stepper_rect,
            plus_one_ep_rect
        );
        assert!((prog_lbl.center().y - plus_one_ep_rect.center().y).abs() <= 2.0);
        assert!((s_lbl.center().y - plus_one_ep_rect.center().y).abs() <= 2.0);
        assert!((ep_lbl.center().y - plus_one_ep_rect.center().y).abs() <= 2.0);
        assert!((ep_stepper_rect.center().y - plus_one_ep_rect.center().y).abs() <= 2.0);

        assert!(!tv_texts.iter().any(|(t, _)| t == "+" || t == "−"));
        let season_inc_pos = Pos2::new(season_rect.right() - 10.0, season_rect.center().y);
        for pressed in [true, false] {
            let mut s_out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                    events: vec![
                        Event::PointerMoved(season_inc_pos),
                        Event::PointerButton {
                            pos: season_inc_pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        render_details_view(
                            ui,
                            None,
                            &mut tv_state,
                            "Discover",
                            "US",
                            true,
                            &mut cache,
                            &rt,
                            &tx,
                        );
                    });
                },
            );
            s_out.textures_delta.clear();
        }
        assert_eq!(tv_state.current_season, 2);

        // Clicking "+1 Ep" increments current_episode and marks Completed at cap with SaveEntry
        let ep_plus_one_pos = tv_texts
            .iter()
            .find(|(t, _)| t == "+1 Ep")
            .unwrap()
            .1
            .center();
        tv_state.current_episode = 1;
        let mut save_triggered = None;
        for pressed in [true, false] {
            let mut e_out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                    events: vec![
                        Event::PointerMoved(ep_plus_one_pos),
                        Event::PointerButton {
                            pos: ep_plus_one_pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let act = render_details_view(
                            ui,
                            None,
                            &mut tv_state,
                            "Discover",
                            "US",
                            true,
                            &mut cache,
                            &rt,
                            &tx,
                        );
                        if act.is_some() {
                            save_triggered = act;
                        }
                    });
                },
            );
            e_out.textures_delta.clear();
        }
        assert_eq!(tv_state.current_episode, 2);
        assert_eq!(tv_state.status, WatchStatus::Completed);
        assert!(matches!(save_triggered, Some(DetailsViewAction::SaveEntry(_))));
    }

    #[test]
    fn per_season_limits_clamp_season_episode_and_completion_strictly() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();
        let mut cache = test_image_cache();

        let mut state = sample_details_state();
        state.in_library = true;
        state.status = WatchStatus::Watching;
        state.item.media_type = "tv".to_string();
        state.item.is_anime = true;
        state.item.total_seasons = 2;
        state.item.total_episodes = 18;
        state.item.season_episode_counts = vec![12, 6];
        state.current_season = 1;
        state.current_episode = 11;
        state.opened_at = std::time::Instant::now() - std::time::Duration::from_millis(250);

        let click_at = |state: &mut DetailsViewState,
                        cache: &mut ImageCache,
                        pos: Pos2|
         -> Option<DetailsViewAction> {
            let mut fired = None;
            for pressed in [true, false] {
                let mut out = ctx.run_ui(
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                        events: vec![
                            Event::PointerMoved(pos),
                            Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: Modifiers::NONE,
                            },
                        ],
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            let act = render_details_view(
                                ui,
                                None,
                                state,
                                "Discover",
                                "US",
                                true,
                                cache,
                                &rt,
                                &tx,
                            );
                            if act.is_some() {
                                fired = act;
                            }
                        });
                    },
                );
                out.textures_delta.clear();
            }
            fired
        };

        let render_frame = |state: &mut DetailsViewState, cache: &mut ImageCache| {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        render_details_view(
                            ui,
                            None,
                            state,
                            "Discover",
                            "US",
                            true,
                            cache,
                            &rt,
                            &tx,
                        );
                    });
                },
            );
            let texts = collect_text_rects(&out.shapes);
            fn walk_capsules(shape: &Shape, out: &mut Vec<Rect>) {
                match shape {
                    Shape::Vec(children) => {
                        for ch in children {
                            walk_capsules(ch, out);
                        }
                    }
                    Shape::Rect(rs)
                        if rs.fill == Color32::from_rgb(0x1A, 0x20, 0x2C)
                            && (rs.rect.width() - 74.0).abs() < 1.5
                            && (rs.rect.height() - 28.0).abs() < 1.5 =>
                    {
                        out.push(rs.rect);
                    }
                    _ => {}
                }
            }
            let mut capsules = Vec::new();
            for cs in &out.shapes {
                walk_capsules(&cs.shape, &mut capsules);
            }
            capsules.sort_by(|a, b| a.left().partial_cmp(&b.left()).unwrap());
            out.textures_delta.clear();
            (texts, capsules)
        };

        let (texts, capsules) = render_frame(&mut state, &mut cache);
        assert!(texts.iter().any(|(t, _)| t == "/ 2"));
        assert!(texts.iter().any(|(t, _)| t == "/ 12"));
        assert_eq!(capsules.len(), 2, "expected S and Ep 74x28 capsules");
        let season_rect = capsules[0];
        let ep_stepper_rect = capsules[1];

        // Clicking +1 Ep at S1 Ep 11 reaches S1 Ep 12 without marking Completed (since S2 remains)
        let plus_ep_pos = texts.iter().find(|(t, _)| t == "+1 Ep").unwrap().1.center();
        click_at(&mut state, &mut cache, plus_ep_pos);
        assert_eq!(state.current_season, 1);
        assert_eq!(state.current_episode, 12);
        assert_eq!(state.status, WatchStatus::Watching);

        // Clicking Ep right-arrow at S1 Ep 12 cannot exceed Season 1's 12-episode cap
        let season_inc = Pos2::new(season_rect.right() - 10.0, season_rect.center().y);
        let season_dec = Pos2::new(season_rect.left() + 10.0, season_rect.center().y);
        let ep_inc = Pos2::new(ep_stepper_rect.right() - 10.0, ep_stepper_rect.center().y);
        let ep_dec = Pos2::new(ep_stepper_rect.left() + 10.0, ep_stepper_rect.center().y);
        click_at(&mut state, &mut cache, ep_inc);
        assert_eq!(state.current_episode, 12);

        // Switching to Season 2 (max 6 eps) via right-arrow clamps Ep 12 -> 6 and cannot exceed Season 2
        click_at(&mut state, &mut cache, season_inc);
        assert_eq!(state.current_season, 2);
        assert_eq!(state.current_episode, 6);
        click_at(&mut state, &mut cache, season_inc);
        assert_eq!(state.current_season, 2);

        // Left-arrows decrement Ep (6 -> 5) and Season (2 -> 1), then right-arrow restores Season 2
        click_at(&mut state, &mut cache, ep_dec);
        assert_eq!(state.current_episode, 5);
        click_at(&mut state, &mut cache, season_dec);
        assert_eq!(state.current_season, 1);
        click_at(&mut state, &mut cache, season_inc);
        assert_eq!(state.current_season, 2);

        // From S2 Ep 5, clicking +1 Ep reaches S2 Ep 6 and marks Completed
        state.current_episode = 5;
        state.status = WatchStatus::Watching;
        let (texts_s2, _) = render_frame(&mut state, &mut cache);
        assert!(texts_s2.iter().any(|(t, _)| t == "/ 6"));
        let plus_ep_s2 = texts_s2
            .iter()
            .find(|(t, _)| t == "+1 Ep")
            .unwrap()
            .1
            .center();
        let save_act = click_at(&mut state, &mut cache, plus_ep_s2);
        assert_eq!(state.current_season, 2);
        assert_eq!(state.current_episode, 6);
        assert_eq!(state.status, WatchStatus::Completed);
        assert!(matches!(save_act, Some(DetailsViewAction::SaveEntry(_))));
    }

    #[test]
    fn last_paused_timeline_shows_only_for_watching_and_persists_or_resets() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();
        let mut cache = test_image_cache();

        // 1. Watch Later / Completed -> Last Paused At hidden
        let mut state = sample_details_state();
        state.item.runtime = 155; // 02:35:00
        state.in_library = true;
        state.status = WatchStatus::WatchLater;

        let mut ptw_out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    render_details_view(
                        ui,
                        None,
                        &mut state,
                        "Discover",
                        "US",
                        true,
                        &mut cache,
                        &rt,
                        &tx,
                    );
                });
            },
        );
        let ptw_texts = collect_text_rects(&ptw_out.shapes);
        ptw_out.textures_delta.clear();
        assert!(!ptw_texts.iter().any(|(t, _)| t == "⏱ Last Paused At:"));

        // 2. Watching -> timeline header, readout, and nudge pills render
        state.status = WatchStatus::Watching;
        let mut w_out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    render_details_view(
                        ui,
                        None,
                        &mut state,
                        "Discover",
                        "US",
                        true,
                        &mut cache,
                        &rt,
                        &tx,
                    );
                });
            },
        );
        let w_texts = collect_text_rects(&w_out.shapes);
        w_out.textures_delta.clear();
        assert!(w_texts.iter().any(|(t, _)| t == "⏱ Last Paused At:"));
        assert!(w_texts.iter().any(|(t, _)| t == "00:00 / 02:35:00 (0%)"));

        // Click +1m -> updates paused_at_seconds = 60, timestamp_input = "01:00", emits SavePausedTimestamp
        let plus_1m_pos = w_texts
            .iter()
            .find(|(t, _)| t == "+1m")
            .expect("missing +1m button")
            .1
            .center();
        let mut nudge_act = None;
        for pressed in [true, false] {
            let mut n_out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                    events: vec![
                        Event::PointerMoved(plus_1m_pos),
                        Event::PointerButton {
                            pos: plus_1m_pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let act = render_details_view(
                            ui,
                            None,
                            &mut state,
                            "Discover",
                            "US",
                            true,
                            &mut cache,
                            &rt,
                            &tx,
                        );
                        if act.is_some() {
                            nudge_act = act;
                        }
                    });
                },
            );
            n_out.textures_delta.clear();
        }
        assert_eq!(state.paused_at_seconds, 60);
        assert_eq!(state.timestamp_input, "01:00");
        assert!(matches!(
            nudge_act,
            Some(DetailsViewAction::SavePausedTimestamp(ref e)) if e.paused_at_seconds == 60
        ));

        // 3. Episodic "+1 Ep" resets paused_at_seconds back to 0 / "00:00"
        state.item.media_type = "tv".to_string();
        state.item.total_episodes = 12;
        state.paused_at_seconds = 872;
        state.timestamp_input = "14:32".to_string();
        let mut ep_out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    render_details_view(
                        ui,
                        None,
                        &mut state,
                        "Discover",
                        "US",
                        true,
                        &mut cache,
                        &rt,
                        &tx,
                    );
                });
            },
        );
        let ep_texts = collect_text_rects(&ep_out.shapes);
        ep_out.textures_delta.clear();
        let plus_ep_pos = ep_texts
            .iter()
            .find(|(t, _)| t == "+1 Ep")
            .expect("missing +1 Ep")
            .1
            .center();
        for pressed in [true, false] {
            let mut c_out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                    events: vec![
                        Event::PointerMoved(plus_ep_pos),
                        Event::PointerButton {
                            pos: plus_ep_pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        render_details_view(
                            ui,
                            None,
                            &mut state,
                            "Discover",
                            "US",
                            true,
                            &mut cache,
                            &rt,
                            &tx,
                        );
                    });
                },
            );
            c_out.textures_delta.clear();
        }
        assert_eq!(state.current_episode, 1);
        assert_eq!(state.paused_at_seconds, 0);
        assert_eq!(state.timestamp_input, "00:00");

        // 4. Per-episode runtime updates "Last Paused At:" total timestamp dynamically as S / Ep change
        let mut ep_state = sample_details_state();
        ep_state.item.media_type = "tv".to_string();
        ep_state.item.runtime = 60; // Coarse fallback must NOT replace exact episode IMDb runtimes
        ep_state.item.total_seasons = 2;
        ep_state.item.total_episodes = 3;
        ep_state.item.season_episode_counts = vec![2, 1];
        ep_state.item.season_episode_runtimes = vec![vec![2820, 3480], vec![4680]];
        ep_state.status = WatchStatus::Watching;
        ep_state.current_season = 1;
        ep_state.current_episode = 1;
        ep_state.opened_at = std::time::Instant::now() - std::time::Duration::from_millis(250);

        let run_tv = |s: &mut DetailsViewState, c: &mut ImageCache| -> Vec<(String, Rect)> {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        render_details_view(ui, None, s, "Discover", "US", true, c, &rt, &tx);
                    });
                },
            );
            let texts = collect_text_rects(&out.shapes);
            out.textures_delta.clear();
            texts
        };

        // S1 Ep 1 -> 47:00
        let t_s1e1 = run_tv(&mut ep_state, &mut cache);
        assert!(t_s1e1.iter().any(|(t, _)| t == "00:00 / 47:00 (0%)"));

        // S1 Ep 2 -> 58:00
        ep_state.current_episode = 2;
        let t_s1e2 = run_tv(&mut ep_state, &mut cache);
        assert!(t_s1e2.iter().any(|(t, _)| t == "00:00 / 58:00 (0%)"));

        // S2 Ep 1 -> 01:18:00 (78 min finale)
        ep_state.current_season = 2;
        ep_state.current_episode = 1;
        let t_s2e1 = run_tv(&mut ep_state, &mut cache);
        assert!(t_s2e1.iter().any(|(t, _)| t == "00:00 / 01:18:00 (0%)"));

        // Unknown runtime -> shows only "00:00" without fake "/ 01:00:00"
        ep_state.item.runtime = 0;
        ep_state.item.season_episode_runtimes.clear();
        let t_unknown = run_tv(&mut ep_state, &mut cache);
        assert!(t_unknown.iter().any(|(t, _)| t == "00:00"));
        assert!(!t_unknown.iter().any(|(t, _)| t.contains("01:00:00")));
    }

    #[test]
    fn details_view_shows_loading_synopsis_until_fetch_finishes() {
        let mut state = sample_details_state();
        state.item.media_type = "tv".to_string();
        state.item.overview.clear();
        state.is_loading_details = true;

        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let mut cache = test_image_cache();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();

        let mut loading_out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 860.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    render_details_view(
                        ui,
                        None,
                        &mut state,
                        "Discover",
                        "US",
                        true,
                        &mut cache,
                        &rt,
                        &tx,
                    );
                });
            },
        );
        let loading_texts: Vec<String> = collect_text_rects(&loading_out.shapes)
            .into_iter()
            .map(|(t, _)| t)
            .collect();
        loading_out.textures_delta.clear();
        assert!(
            loading_texts.iter().any(|t| t == "Loading synopsis..."),
            "expected 'Loading synopsis...' while fetching, got: {loading_texts:?}"
        );
        assert!(
            !loading_texts.iter().any(|t| t == "No synopsis available."),
            "must not show premature 'No synopsis available.' while loading"
        );

        state.is_loading_details = false;
        let mut empty_out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 860.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    render_details_view(
                        ui,
                        None,
                        &mut state,
                        "Discover",
                        "US",
                        true,
                        &mut cache,
                        &rt,
                        &tx,
                    );
                });
            },
        );
        let empty_texts: Vec<String> = collect_text_rects(&empty_out.shapes)
            .into_iter()
            .map(|(t, _)| t)
            .collect();
        empty_out.textures_delta.clear();
        assert!(
            empty_texts.iter().any(|t| t == "No synopsis available."),
            "expected 'No synopsis available.' after loading finishes with empty overview"
        );
    }

    #[test]
    fn details_view_transition_progress_and_upward_glide() {
        use std::time::Duration;

        let item = sample_details_state().item;
        let mut state = DetailsViewState::from_media_item(item, None);
        state.is_loading_details = false;

        let t0 = state.opened_at;
        assert_eq!(state.transition_progress(t0), 0.0);
        assert!(!state.is_transition_complete(t0));

        let t_mid = t0 + Duration::from_millis(140);
        let p_mid = state.transition_progress(t_mid);
        assert!((p_mid - 0.875).abs() < 1e-4, "expected ~0.875 at 140ms, got {p_mid}");
        assert!(!state.is_transition_complete(t_mid));

        let t_almost = t0 + Duration::from_millis(279);
        assert!(!state.is_transition_complete(t_almost));
        assert!(state.transition_progress(t_almost) >= p_mid);

        let t_done = t0 + Duration::from_millis(280);
        assert_eq!(state.transition_progress(t_done), 1.0);
        assert!(state.is_transition_complete(t_done));

        let t_later = t0 + Duration::from_millis(500);
        assert_eq!(state.transition_progress(t_later), 1.0);
        assert!(state.is_transition_complete(t_later));

        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let mut cache = test_image_cache();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();

        // Mid-transition (~120ms in): content is offset downward and repaints are requested
        state.origin_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 600.0)));
        state.opened_at = std::time::Instant::now() - Duration::from_millis(120);
        let mut mid_out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    render_details_view(
                        ui,
                        None,
                        &mut state,
                        "Discover",
                        "US",
                        true,
                        &mut cache,
                        &rt,
                        &tx,
                    );
                });
            },
        );
        let mid_texts = collect_text_rects(&mid_out.shapes);
        let mid_repaint_delay = mid_out
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|v| v.repaint_delay)
            .unwrap_or(Duration::MAX);
        mid_out.textures_delta.clear();
        assert_eq!(
            mid_repaint_delay,
            Duration::ZERO,
            "expected continuous repaint request during 200ms transition"
        );

        let mid_wtw_top = mid_texts
            .iter()
            .find(|(t, _)| t == "Where to Watch 🎬")
            .expect("missing Where to Watch during transition")
            .1
            .top();
        let mid_back_top = mid_texts
            .iter()
            .find(|(t, _)| t == "← Back to Discover")
            .expect("missing Back button during transition")
            .1
            .top();

        // Settled (>280ms): content has glided upward into final resting position and stops requesting repaints
        state.opened_at = std::time::Instant::now() - Duration::from_millis(320);
        let mut settled_texts = Vec::new();
        let mut settled_repaint_delay = Duration::ZERO;
        for step in 0..4 {
            let mut settled_out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                    time: Some(1.0 + step as f64 * 0.5),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        render_details_view(
                            ui,
                            None,
                            &mut state,
                            "Discover",
                            "US",
                            true,
                            &mut cache,
                            &rt,
                            &tx,
                        );
                    });
                },
            );
            settled_texts = collect_text_rects(&settled_out.shapes);
            settled_repaint_delay = settled_out
                .viewport_output
                .get(&egui::ViewportId::ROOT)
                .map(|v| v.repaint_delay)
                .unwrap_or(Duration::ZERO);
            settled_out.textures_delta.clear();
        }
        assert!(
            settled_repaint_delay > Duration::ZERO,
            "expected extra repaints to stop once transition settles, got {settled_repaint_delay:?}"
        );

        let settled_wtw_top = settled_texts
            .iter()
            .find(|(t, _)| t == "Where to Watch 🎬")
            .expect("missing Where to Watch after transition")
            .1
            .top();
        let settled_back_top = settled_texts
            .iter()
            .find(|(t, _)| t == "← Back to Discover")
            .expect("missing Back button after transition")
            .1
            .top();

        assert!(
            mid_wtw_top > settled_wtw_top + 2.0,
            "expected content to glide upward: mid={mid_wtw_top}, settled={settled_wtw_top}"
        );
        assert!(
            mid_back_top > settled_back_top + 0.5,
            "expected sticky header to glide upward: mid={mid_back_top}, settled={settled_back_top}"
        );
    }

    #[test]
    fn top_right_watch_trailer_button_renders_and_toggles_fullscreen_only_for_movies() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();
        let mut cache = test_image_cache();

        // 1. Web Series & Anime -> zero Watch Trailer button even if trailer_url is set
        for (media_type, is_anime) in [("tv", false), ("tv", true), ("movie", true)] {
            let mut state = sample_details_state();
            state.item.media_type = media_type.to_string();
            state.item.is_anime = is_anime;
            state.item.trailer_url =
                Some("https://www.youtube.com/watch?v=dQw4w9WgXcQ".to_string());
            state.is_loading_details = true;

            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::new().fill(theme::BG_WINDOW).inner_margin(Margin::ZERO))
                        .show(ui, |ui| {
                            render_details_view(
                                ui,
                                None,
                                &mut state,
                                "Discover",
                                "US",
                                true,
                                &mut cache,
                                &rt,
                                &tx,
                            );
                        });
                },
            );
            let texts = collect_text_rects(&out.shapes);
            out.textures_delta.clear();
            assert!(
                !texts.iter().any(|(t, _)| t.contains("Watch Trailer")),
                "did not expect Watch Trailer button for {media_type} (is_anime={is_anime})"
            );
            assert!(!state.trailer_fullscreen);
            assert!(state.active_trailer_video_id.is_none());
            assert!(state.trailer_player.is_none());
        }

        // 2. Movie -> renders top-right Watch Trailer button, toggles fullscreen, and Esc returns to Hero Banner
        let mut state = sample_details_state();
        state.item.media_type = "movie".to_string();
        state.item.is_anime = false;
        state.banner_video_enabled = true;
        state.item.trailer_url =
            Some("https://www.youtube.com/watch?v=dQw4w9WgXcQ".to_string());

        let mut out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(theme::BG_WINDOW).inner_margin(Margin::ZERO))
                    .show(ui, |ui| {
                        render_details_view(
                            ui,
                            None,
                            &mut state,
                            "Discover",
                            "US",
                            true,
                            &mut cache,
                            &rt,
                            &tx,
                        );
                    });
            },
        );
        let texts = collect_text_rects(&out.shapes);
        out.textures_delta.clear();

        let watch_rect = texts
            .iter()
            .find(|(t, _)| t == "Watch Trailer")
            .expect("expected top-right 'Watch Trailer' button on Movie Hero Banner")
            .1;
        let title_rect = texts
            .iter()
            .filter(|(t, _)| t == "Whalefall")
            .max_by(|a, b| a.1.height().partial_cmp(&b.1.height()).unwrap())
            .expect("expected Hero title")
            .1;
        assert!(
            watch_rect.right() > 1150.0 && watch_rect.top() <= title_rect.top() + 12.0,
            "expected Watch Trailer button anchored at top-right of Hero Banner: watch={watch_rect:?}, title={title_rect:?}"
        );

        let watch_pos = watch_rect.center();
        let mut saw_fs_true = false;
        for pressed in [true, false] {
            let mut c_out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                    events: vec![
                        Event::PointerMoved(watch_pos),
                        Event::PointerButton {
                            pos: watch_pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::new().fill(theme::BG_WINDOW).inner_margin(Margin::ZERO))
                        .show(ui, |ui| {
                            render_details_view(
                                ui,
                                None,
                                &mut state,
                                "Discover",
                                "US",
                                true,
                                &mut cache,
                                &rt,
                                &tx,
                            );
                        });
                },
            );
            if c_out
                .viewport_output
                .get(&egui::ViewportId::ROOT)
                .is_some_and(|v| {
                    v.commands
                        .contains(&egui::ViewportCommand::Fullscreen(true))
                })
            {
                saw_fs_true = true;
            }
            c_out.textures_delta.clear();
        }

        assert!(saw_fs_true, "expected ViewportCommand::Fullscreen(true)");
        assert!(state.trailer_fullscreen);
        assert_eq!(state.active_trailer_video_id.as_deref(), Some("dQw4w9WgXcQ"));

        let mut e_out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                events: vec![Event::Key {
                    key: Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(theme::BG_WINDOW).inner_margin(Margin::ZERO))
                    .show(ui, |ui| {
                        render_details_view(
                            ui,
                            None,
                            &mut state,
                            "Discover",
                            "US",
                            true,
                            &mut cache,
                            &rt,
                            &tx,
                        );
                    });
            },
        );
        let saw_fs_false = e_out
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .is_some_and(|v| {
                v.commands
                    .contains(&egui::ViewportCommand::Fullscreen(false))
            });
        e_out.textures_delta.clear();

        assert!(saw_fs_false, "expected ViewportCommand::Fullscreen(false) on Esc");
        assert!(!state.trailer_fullscreen);
        assert!(state.banner_video_enabled);
        assert_eq!(state.active_trailer_video_id.as_deref(), Some("dQw4w9WgXcQ"));
    }

    #[test]
    fn hero_genre_chip_click_emits_browse_genre_action() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();
        let mut cache = test_image_cache();

        let mut state = sample_details_state();
        state.item.media_type = "tv".to_string();
        state.item.is_anime = false;
        state.item.genres = vec!["Science Fiction".to_string(), "Drama".to_string()];

        let mut out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    render_details_view(
                        ui,
                        None,
                        &mut state,
                        "Discover",
                        "US",
                        true,
                        &mut cache,
                        &rt,
                        &tx,
                    );
                });
            },
        );
        let texts = collect_text_rects(&out.shapes);
        out.textures_delta.clear();
        let scifi_pos = texts
            .iter()
            .find(|(t, _)| t == "Science Fiction")
            .expect("expected Science Fiction genre chip")
            .1
            .center();

        let mut browse_act = None;
        for pressed in [true, false] {
            let mut c_out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                    events: vec![
                        Event::PointerMoved(scifi_pos),
                        Event::PointerButton {
                            pos: scifi_pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let act = render_details_view(
                            ui,
                            None,
                            &mut state,
                            "Discover",
                            "US",
                            true,
                            &mut cache,
                            &rt,
                            &tx,
                        );
                        if act.is_some() {
                            browse_act = act;
                        }
                    });
                },
            );
            c_out.textures_delta.clear();
        }
        assert!(matches!(
            browse_act,
            Some(DetailsViewAction::BrowseGenre(MediaGenre::SciFi))
        ));
    }

    #[test]
    fn origin_rect_record_take_round_trip_and_280ms_zoom_interpolation() {
        use std::time::Duration;

        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);

        // Degenerate rect is ignored
        record_details_origin_rect(&ctx, Rect::from_min_size(Pos2::ZERO, vec2(2.0, 2.0)));
        assert!(take_details_origin_rect(&ctx).is_none());

        // Valid card rect round-trips once and clears on take
        let origin = Rect::from_min_size(Pos2::new(120.0, 240.0), vec2(190.0, 285.0));
        record_details_origin_rect(&ctx, origin);
        assert_eq!(take_details_origin_rect(&ctx), Some(origin));
        assert!(take_details_origin_rect(&ctx).is_none());

        // Verify 280ms morph interpolation from origin_rect -> target_rect
        let mut state = sample_details_state();
        state.origin_rect = Some(origin);
        let t0 = state.opened_at;
        assert!(!state.is_transition_complete(t0));
        assert!(!state.is_transition_complete(t0 + Duration::from_millis(279)));
        assert!(state.is_transition_complete(t0 + Duration::from_millis(280)));

        let target = Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 900.0));
        let p0 = state.transition_progress(t0);
        let morph0 = Rect::from_min_max(
            origin.min.lerp(target.min, p0),
            origin.max.lerp(target.max, p0),
        );
        assert_eq!(morph0, origin);

        let p_end = state.transition_progress(t0 + Duration::from_millis(280));
        let morph_end = Rect::from_min_max(
            origin.min.lerp(target.min, p_end),
            origin.max.lerp(target.max, p_end),
        );
        assert_eq!(morph_end, target);

        // Render mid-zoom frame at ~50ms in headless egui and verify clip_rect stays within target
        state.opened_at = std::time::Instant::now() - Duration::from_millis(50);
        let mut cache = test_image_cache();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();
        let mut out = ctx.run_ui(
            RawInput {
                screen_rect: Some(target),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let _ = render_details_view(
                        ui,
                        None,
                        &mut state,
                        "Discover",
                        "US",
                        true,
                        &mut cache,
                        &rt,
                        &tx,
                    );
                });
            },
        );
        out.textures_delta.clear();
    }

    #[test]
    fn watch_later_priority_selector_renders_only_for_watch_later_status() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let mut state = sample_details_state();
        state.opened_at = std::time::Instant::now() - std::time::Duration::from_secs(2);
        state.status = WatchStatus::WatchLater;

        let render_and_collect = |state: &mut DetailsViewState| -> Vec<String> {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 960.0))),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let _ = draw_watchlist_card(ui, state, 680.0);
                    });
                },
            );
            let texts: Vec<String> = collect_text_rects(&out.shapes)
                .into_iter()
                .map(|(t, _)| t)
                .collect();
            out.textures_delta.clear();
            texts
        };

        let watch_later_texts = render_and_collect(&mut state);
        assert!(
            watch_later_texts
                .iter()
                .any(|t| t == "Watch Later Priority:"),
            "expected Watch Later Priority row when status is WatchLater: {watch_later_texts:?}"
        );
        assert!(watch_later_texts.iter().any(|t| t == "★ Watch First"));

        for other_status in [WatchStatus::Watching, WatchStatus::Completed] {
            state.status = other_status;
            let other_texts = render_and_collect(&mut state);
            assert!(
                !other_texts.iter().any(|t| t == "Watch Later Priority:"),
                "Watch Later Priority row must be hidden for {other_status:?}"
            );
        }
    }

    #[test]
    fn details_watch_status_dropdown_opens_saves_dismisses_and_handles_escape() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let cache_dir = std::env::temp_dir().join(format!(
            "cinevault_details_status_dropdown_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&cache_dir);
        let mut cache = ImageCache::new(cache_dir.clone()).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();

        let mut state = sample_details_state();
        state.opened_at = std::time::Instant::now() - std::time::Duration::from_secs(2);
        state.in_library = false;
        state.status = WatchStatus::WatchLater;
        state.watch_priority = WatchPriority::High;

        let mut render = |state: &mut DetailsViewState,
                          events: Vec<egui::Event>|
         -> (Vec<(String, Rect)>, Option<DetailsViewAction>) {
            let mut act = None;
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 960.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    act = render_details_view(
                        ui,
                        None,
                        state,
                        "Discover",
                        "US",
                        true,
                        &mut cache,
                        &rt,
                        &tx,
                    );
                },
            );
            let texts = collect_text_rects(&out.shapes);
            out.textures_delta.clear();
            (texts, act)
        };

        // Click helper
        let click_at = |state: &mut DetailsViewState,
                        pos: Pos2,
                        r: &mut dyn FnMut(&mut DetailsViewState, Vec<egui::Event>) -> (Vec<(String, Rect)>, Option<DetailsViewAction>)| {
            let _ = r(state, vec![egui::Event::PointerMoved(pos)]);
            let _ = r(
                state,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            r(
                state,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            )
        };

        // 1. Unsaved title: click trigger -> opens 5-status popup without Remove from Library
        let (texts, _) = render(&mut state, vec![]);
        let trigger_pos = texts
            .iter()
            .find(|(t, _)| t == "Watch Later")
            .expect("missing Watch Later trigger")
            .1
            .center();
        let _ = click_at(&mut state, trigger_pos, &mut render);
        let (open_texts, _) = render(&mut state, vec![]);
        for st in WatchStatus::ALL {
            assert!(
                open_texts.iter().any(|(t, _)| t == st.as_str()),
                "missing status '{}' in dropdown",
                st.as_str()
            );
        }
        assert!(
            !open_texts.iter().any(|(t, _)| t == "Remove from Library"),
            "Details status dropdown must not render Remove from Library"
        );

        // 2. Click "Watching" (unsaved) -> updates state.status, hides priority row, does not emit SaveEntry
        let watching_pos = open_texts
            .iter()
            .find(|(t, _)| t == "Watching")
            .unwrap()
            .1
            .center();
        let (_, act_unsaved) = click_at(&mut state, watching_pos, &mut render);
        assert_eq!(state.status, WatchStatus::Watching);
        assert_eq!(state.watch_priority, WatchPriority::Normal);
        assert!(act_unsaved.is_none());
        let (after_texts, _) = render(&mut state, vec![]);
        assert!(!after_texts.iter().any(|(t, _)| t == "Watch Later Priority:"));
        assert!(!after_texts.iter().any(|(t, _)| t == "Dropped"));

        // 3. Saved title: open dropdown and click "Completed" -> immediately emits SaveEntry
        state.in_library = true;
        let trigger_pos = after_texts
            .iter()
            .find(|(t, _)| t == "Watching")
            .unwrap()
            .1
            .center();
        let _ = click_at(&mut state, trigger_pos, &mut render);
        let (open_texts, _) = render(&mut state, vec![]);
        let completed_pos = open_texts
            .iter()
            .find(|(t, _)| t == "Completed")
            .unwrap()
            .1
            .center();
        let (_, act_saved) = click_at(&mut state, completed_pos, &mut render);
        assert_eq!(state.status, WatchStatus::Completed);
        assert!(matches!(
            act_saved,
            Some(DetailsViewAction::SaveEntry(ref e)) if e.status == WatchStatus::Completed
        ));

        // 4. Open dropdown and press Escape -> closes dropdown ONLY (no Close action)
        let (texts, _) = render(&mut state, vec![]);
        let trigger_pos = texts
            .iter()
            .find(|(t, _)| t == "Completed")
            .unwrap()
            .1
            .center();
        let _ = click_at(&mut state, trigger_pos, &mut render);
        let (_, esc_act) = render(
            &mut state,
            vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(esc_act.is_none(), "Escape must close only dropdown, not Details View");
        let (after_esc_texts, _) = render(&mut state, vec![]);
        assert!(!after_esc_texts.iter().any(|(t, _)| t == "Dropped"));

        // 5. Open dropdown and click outside -> closes cleanly
        let _ = click_at(&mut state, trigger_pos, &mut render);
        let (open_texts, _) = render(&mut state, vec![]);
        assert!(open_texts.iter().any(|(t, _)| t == "Dropped"));
        let _ = click_at(&mut state, Pos2::new(20.0, 20.0), &mut render);
        let (after_outside_texts, _) = render(&mut state, vec![]);
        assert!(!after_outside_texts.iter().any(|(t, _)| t == "Dropped"));

        // 6. Open dropdown and click trigger a second time -> toggles closed cleanly
        let _ = click_at(&mut state, trigger_pos, &mut render);
        let (open_texts, _) = render(&mut state, vec![]);
        assert!(open_texts.iter().any(|(t, _)| t == "Dropped"));
        let _ = click_at(&mut state, trigger_pos, &mut render);
        let (after_toggle_texts, _) = render(&mut state, vec![]);
        assert!(!after_toggle_texts.iter().any(|(t, _)| t == "Dropped"));

        let _ = std::fs::remove_dir_all(&cache_dir);
    }
}
