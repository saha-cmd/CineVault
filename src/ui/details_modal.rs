use crate::image_cache::ImageCache;
use crate::models::{AppEvent, LibraryEntry, MediaItem, WatchProvider, WatchStatus};
use crate::ui::theme;
use egui::{
    vec2, Align, Align2, Color32, CornerRadius, CursorIcon, Key, Layout, Margin, Pos2, Rect,
    RichText, ScrollArea, Sense, Shape, Stroke, StrokeKind,
};
use std::sync::mpsc;

const MAX_CONTAINER_WIDTH: f32 = 1440.0;
const OUTER_SIDE_MARGIN: f32 = 28.0;
const HERO_MIN_HEIGHT: f32 = 344.0;
const HERO_MAX_INFO_WIDTH: f32 = 580.0;
const TWO_COL_BREAKPOINT: f32 = 960.0;
const COL_GUTTER: f32 = 16.0;

const ANIME_WATCH_LINKS: [(&str, &str); 2] = [
    ("Anikoto", "https://anikoto.cz/home"),
    ("AniWatch", "https://aniwatchtv.ro/#"),
];
const MEDIA_WATCH_LINKS: [(&str, &str); 2] = [
    ("Net11", "https://net11.cc/home"),
    ("Vidbox", "https://vidbox.cx/"),
];

fn watch_links_for_category(is_anime: bool) -> &'static [(&'static str, &'static str); 2] {
    if is_anime {
        &ANIME_WATCH_LINKS
    } else {
        &MEDIA_WATCH_LINKS
    }
}

pub struct DetailsViewState {
    pub item: MediaItem,
    pub in_library: bool,
    pub is_loading_details: bool,
    pub details_error: Option<String>,
    pub status: WatchStatus,
    pub personal_rating: i32,
    pub current_season: i32,
    pub current_episode: i32,
    pub personal_notes: String,
    pub date_added: String,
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
                Self {
                    item: merged,
                    in_library: true,
                    is_loading_details: true,
                    details_error: None,
                    status: entry.status,
                    personal_rating: entry.personal_rating,
                    current_season: entry.current_season.max(1),
                    current_episode: entry.current_episode.max(0),
                    personal_notes: entry.personal_notes.clone(),
                    date_added: entry.date_added.clone(),
                }
            }
            None => {
                let mut fresh_item = item;
                fresh_item.watch_providers = None;
                Self {
                    item: fresh_item,
                    in_library: false,
                    is_loading_details: true,
                    details_error: None,
                    status: WatchStatus::PlanToWatch,
                    personal_rating: 0,
                    current_season: 1,
                    current_episode: 0,
                    personal_notes: String::new(),
                    date_added: String::new(),
                }
            }
        }
    }

    pub fn apply_loaded_details(&mut self, full: MediaItem, is_final: bool) {
        self.item = full;
        self.is_loading_details = !is_final;
        self.details_error = None;
        if self.item.total_episodes > 0 && self.current_episode > self.item.total_episodes {
            self.current_episode = self.item.total_episodes;
        }
    }

    pub fn to_library_entry(&self) -> LibraryEntry {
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
            status: self.status,
            personal_rating: self.personal_rating.clamp(0, 10),
            personal_notes: self.personal_notes.clone(),
            current_season: self.current_season.max(1),
            current_episode: if self.item.total_episodes > 0 {
                self.current_episode.clamp(0, self.item.total_episodes)
            } else {
                self.current_episode.max(0)
            },
            date_added: self.date_added.clone(),
            date_updated: String::new(),
        }
    }
}

pub enum DetailsViewAction {
    Close,
    SaveEntry(LibraryEntry),
    RemoveEntry {
        imdb_id: String,
        tmdb_id: i64,
        media_type: String,
    },
    OpenUrl { url: String, label: Option<&'static str> },
}

pub fn render_details_view(
    ui: &mut egui::Ui,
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
    let popup_was_open = egui::Popup::is_any_open(&ctx);
    let mut notes_active = false;

    ui.add_space(14.0);

    let (header_w, header_pad) = widescreen_container_metrics(ui.available_width());

    // Top sub-header bar: Back button + Breadcrumb trail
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

                let (_, _, cat_label) = theme::category_badge_colors(state.item.badge_category());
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

    ui.add_space(12.0);

    ScrollArea::vertical()
        .id_salt(("details_scroll", state.item.unique_key()))
        .hscroll(false)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let (content_w, side_pad) = widescreen_container_metrics(ui.available_width());

            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_space(side_pad);

                ui.vertical(|ui| {
                    ui.set_width(content_w);
                    ui.set_max_width(content_w);
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);

                    // 1. Unified Full-Bleed Gradient Hero Card
                    if let Some(hero_act) = draw_hero_card(
                        ui,
                        &ctx,
                        state,
                        content_w,
                        image_cache,
                        runtime,
                        tx,
                    ) {
                        action = Some(hero_act);
                    }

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

    if action.is_none()
        && allow_escape
        && !popup_was_open
        && !notes_active
        && !ctx.text_edit_focused()
        && ctx.input(|i| i.key_pressed(Key::Escape))
    {
        action = Some(DetailsViewAction::Close);
    }

    action
}

fn draw_hero_card(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    state: &DetailsViewState,
    content_w: f32,
    image_cache: &mut ImageCache,
    runtime: &tokio::runtime::Runtime,
    tx: &mpsc::Sender<AppEvent>,
) -> Option<DetailsViewAction> {
    let mut action: Option<DetailsViewAction> = None;

    let bg_base_idx = ui.painter().add(Shape::Noop);
    let bg_img_idx = ui.painter().add(Shape::Noop);
    let bg_scrim_idx = ui.painter().add(Shape::Noop);

    let hero_resp = egui::Frame::new()
        .fill(Color32::TRANSPARENT)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::symmetric(22, 20))
        .show(ui, |ui| {
            let inner_w = (content_w - 44.0).max(260.0);
            ui.set_width(inner_w);
            ui.set_max_width(inner_w);
            ui.set_min_height(HERO_MIN_HEIGHT - 40.0);

            ui.scope(|ui| {
                ui.spacing_mut().item_spacing = vec2(24.0, 0.0);
                ui.horizontal_top(|ui| {
                    // Left — Poster (210.0 x 304.0)
                    let poster_size = vec2(210.0, 304.0);
                    let (poster_rect, _) = ui.allocate_exact_size(poster_size, Sense::hover());
                    if let Some(tid) = image_cache.get_or_request(
                        ctx,
                        "w500",
                        &state.item.poster_path,
                        runtime,
                        tx,
                    ) {
                        egui::Image::new((tid, poster_size))
                            .corner_radius(CornerRadius::same(12))
                            .paint_at(ui, poster_rect);
                    } else {
                        ui.painter().rect_filled(
                            poster_rect,
                            CornerRadius::same(12),
                            Color32::from_rgb(0x1B, 0x22, 0x2F),
                        );
                        ui.painter().text(
                            poster_rect.center(),
                            Align2::CENTER_CENTER,
                            "No Poster",
                            egui::FontId::proportional(13.5),
                            theme::TEXT_MUTED,
                        );
                    }
                    ui.painter().rect_stroke(
                        poster_rect,
                        CornerRadius::same(12),
                        Stroke::new(1.5, Color32::from_rgb(0x33, 0x41, 0x55)),
                        StrokeKind::Inside,
                    );

                    // Right — Info & Action Buttons Column (capped at 580px)
                    let avail_info_w = (inner_w - 210.0 - 24.0).max(220.0);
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

                        // 4. Genre Chips Row
                        if !state.item.genres.is_empty() {
                            ui.add_space(8.0);
                            ui.scope(|ui| {
                                ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                                ui.horizontal_wrapped(|ui| {
                                    for genre in &state.item.genres {
                                        egui::Frame::new()
                                            .fill(Color32::from_rgb(0x1E, 0x25, 0x32))
                                            .stroke(Stroke::new(
                                                1.0,
                                                Color32::from_rgb(0x33, 0x41, 0x55),
                                            ))
                                            .corner_radius(CornerRadius::same(11))
                                            .inner_margin(Margin::symmetric(10, 3))
                                            .show(ui, |ui| {
                                                ui.label(
                                                    RichText::new(genre)
                                                        .size(11.5)
                                                        .color(Color32::from_rgb(0xE2, 0xE8, 0xF0)),
                                                );
                                            });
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
                        let overview = if state.item.overview.trim().is_empty() {
                            "No synopsis available."
                        } else {
                            state.item.overview.as_str()
                        };
                        ui.add(
                            egui::Label::new(
                                RichText::new(overview)
                                    .size(13.0)
                                    .color(Color32::from_rgb(0xD1, 0xD5, 0xDB)),
                            )
                            .wrap(),
                        );

                        // 6. Action Buttons Row (Watch Trailer + Watch Now)
                        ui.add_space(14.0);
                        ui.scope(|ui| {
                            ui.spacing_mut().item_spacing = vec2(12.0, 8.0);
                            ui.horizontal_wrapped(|ui| {
                                if let Some(ref trailer) = state.item.trailer_url {
                                    let tr_hovered_id = ui.make_persistent_id("hero_trailer_btn");
                                    let was_tr_hov = ui
                                        .data(|d| d.get_temp::<bool>(tr_hovered_id).unwrap_or(false));
                                    let tr_btn = egui::Button::new(
                                        RichText::new("▶  Watch Trailer")
                                            .size(13.5)
                                            .strong()
                                            .color(Color32::WHITE),
                                    )
                                    .fill(if was_tr_hov {
                                        Color32::from_rgb(0x4F, 0x46, 0xE5)
                                    } else {
                                        Color32::from_rgb(0x5B, 0x61, 0xF6)
                                    })
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(8))
                                    .min_size(vec2(148.0, 38.0));
                                    let tr_resp = ui
                                        .add(tr_btn)
                                        .on_hover_cursor(CursorIcon::PointingHand);
                                    ui.data_mut(|d| {
                                        d.insert_temp(tr_hovered_id, tr_resp.hovered());
                                    });
                                    if tr_resp.clicked() {
                                        action = Some(DetailsViewAction::OpenUrl {
                                            url: trailer.clone(),
                                            label: None,
                                        });
                                    }
                                }

                                let &(primary_name, primary_url) =
                                    &watch_links_for_category(state.item.is_anime)[0];
                                let wn_hovered_id = ui.make_persistent_id("hero_watch_now_btn");
                                let was_wn_hov = ui
                                    .data(|d| d.get_temp::<bool>(wn_hovered_id).unwrap_or(false));
                                let wn_btn = egui::Button::new(
                                    RichText::new("⚡  Watch Now")
                                        .size(13.5)
                                        .strong()
                                        .color(Color32::WHITE),
                                )
                                .fill(if was_wn_hov {
                                    Color32::from_rgb(0xBE, 0x12, 0x3C)
                                } else {
                                    theme::WATCH_NOW
                                })
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(8))
                                .min_size(vec2(144.0, 38.0));
                                let wn_resp = ui
                                    .add(wn_btn)
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text(primary_url);
                                ui.data_mut(|d| {
                                    d.insert_temp(wn_hovered_id, wn_resp.hovered());
                                });
                                if wn_resp.clicked() {
                                    action = Some(DetailsViewAction::OpenUrl {
                                        url: primary_url.to_string(),
                                        label: Some(primary_name),
                                    });
                                }

                                if state.is_loading_details {
                                    ui.spinner();
                                }
                            });
                        });
                    });
                });
            });
        });

    let hero_rect = hero_resp.response.rect;
    ui.painter().set(
        bg_base_idx,
        Shape::rect_filled(hero_rect, CornerRadius::same(14), Color32::from_rgb(0x0F, 0x14, 0x1C)),
    );

    if !state.item.backdrop_path.is_empty() {
        if let Some(tid) =
            image_cache.get_or_request(ctx, "w1280", &state.item.backdrop_path, runtime, tx)
        {
            let uv = cover_uv_rect(ctx, tid, hero_rect);
            ui.painter().set(
                bg_img_idx,
                Shape::Rect(
                    egui::epaint::RectShape::filled(hero_rect, CornerRadius::same(14), Color32::WHITE)
                        .with_texture(tid, uv),
                ),
            );
        }
    }

    ui.painter().set(bg_scrim_idx, build_hero_scrim_mesh(hero_rect, 14.0));
    ui.painter().rect_stroke(
        hero_rect,
        CornerRadius::same(14),
        Stroke::new(1.0, Color32::from_rgb(0x25, 0x2E, 0x3D)),
        StrokeKind::Inside,
    );

    action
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
            if let Some((site_name, url)) = draw_quick_watch_tiles(ui, state.item.is_anime) {
                action = Some(DetailsViewAction::OpenUrl {
                    url: url.to_string(),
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
    is_anime: bool,
) -> Option<(&'static str, &'static str)> {
    const TILE_W: f32 = 172.0;
    const TILE_H: f32 = 116.0;

    let links = watch_links_for_category(is_anime);
    let mut clicked: Option<(&'static str, &'static str)> = None;

    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = vec2(16.0, 12.0);
        ui.horizontal_wrapped(|ui| {
            for (idx, &(name, url)) in links.iter().enumerate() {
                let is_primary_tile = idx == 0;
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
                    let (bg_col, border_col, tag_bg, tag_label) = if is_primary_tile {
                        (
                            Color32::from_rgb(0x18, 0x1D, 0x27),
                            if active_hov {
                                Color32::from_rgb(0xEF, 0x44, 0x44)
                            } else {
                                Color32::from_rgb(0x2E, 0x37, 0x48)
                            },
                            Color32::from_rgb(0x25, 0x2B, 0x37),
                            "External",
                        )
                    } else {
                        (
                            Color32::from_rgb(0x16, 0x23, 0x3E),
                            if active_hov {
                                Color32::from_rgb(0x60, 0xA5, 0xFA)
                            } else {
                                Color32::from_rgb(0x25, 0x63, 0xEB)
                            },
                            Color32::from_rgb(0x22, 0x30, 0x4D),
                            "Web",
                        )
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
                    if is_primary_tile {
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
                    } else {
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
                        .on_hover_text(url);
                    if tile_resp.clicked() {
                        clicked = Some((name, url));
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
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(18))
        .show(ui, |ui| {
            let inner_w = (col_w - 36.0).max(200.0);
            ui.set_width(inner_w);
            ui.set_max_width(inner_w);
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);

            ui.label(
                RichText::new("My Library & Watchlist")
                    .size(16.0)
                    .strong()
                    .color(Color32::from_rgb(0xF8, 0xFA, 0xFC)),
            );
            ui.add_space(12.0);

            // Row 1 — Status Dropdown (~52% width) + 5-Star Personal Rating
            ui.horizontal(|ui| {
                ui.set_width(inner_w);
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);

                let combo_w = (inner_w * 0.52).max(140.0);
                ui.scope(|ui| {
                    ui.spacing_mut().interact_size.y = 34.0;
                    egui::ComboBox::from_id_salt("details_status_combo")
                        .width(combo_w)
                        .selected_text(
                            RichText::new(state.status.as_str())
                                .size(13.0)
                                .color(theme::status_accent(state.status)),
                        )
                        .show_ui(ui, |ui| {
                            for s in WatchStatus::ALL {
                                ui.selectable_value(&mut state.status, s, s.as_str());
                            }
                        });
                });

                ui.add_space(14.0);

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = vec2(4.0, 0.0);
                    ui.label(
                        RichText::new("Personal rating:")
                            .size(13.0)
                            .color(Color32::from_rgb(0xCB, 0xD5, 0xE1)),
                    );

                    ui.scope(|ui| {
                        ui.spacing_mut().item_spacing = vec2(2.0, 0.0);
                        ui.spacing_mut().button_padding = vec2(1.0, 0.0);
                        let filled_stars = (state.personal_rating + 1) / 2;
                        let rating_tooltip = format!("{}/10", state.personal_rating);

                        for star_idx in 1..=5 {
                            let is_filled = star_idx <= filled_stars;
                            let star_col = if is_filled {
                                Color32::from_rgb(0xFB, 0xBF, 0x24)
                            } else {
                                Color32::from_rgb(0x37, 0x41, 0x51)
                            };
                            let star_btn = egui::Button::new(
                                RichText::new("★").size(19.0).color(star_col),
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
                    });
                });
            });

            // Row 2 — Season / Episode Progress
            if state.item.is_episodic() {
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.set_width(inner_w);
                    ui.spacing_mut().item_spacing = vec2(6.0, 0.0);

                    ui.label(
                        RichText::new("Season / Episode Progress:")
                            .size(13.0)
                            .color(Color32::from_rgb(0xCB, 0xD5, 0xE1)),
                    );
                    ui.label(
                        RichText::new(format!(
                            "S{} Ep {}",
                            state.current_season.max(1),
                            state.current_episode
                        ))
                        .size(13.0)
                        .strong()
                        .color(Color32::from_rgb(0xF8, 0xFA, 0xFC)),
                    );

                    ui.add_space(4.0);
                    ui.label(RichText::new("S").size(12.0).color(theme::TEXT_MUTED));
                    ui.add(
                        egui::DragValue::new(&mut state.current_season)
                            .range(1..=999)
                            .speed(0.2),
                    );
                    ui.label(RichText::new("Ep").size(12.0).color(theme::TEXT_MUTED));
                    let max_ep = if state.item.total_episodes > 0 {
                        state.item.total_episodes
                    } else {
                        9999
                    };
                    ui.add(
                        egui::DragValue::new(&mut state.current_episode)
                            .range(0..=max_ep)
                            .speed(0.2),
                    );

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let at_cap = state.item.total_episodes > 0
                            && state.current_episode >= state.item.total_episodes;
                        ui.scope(|ui| {
                            ui.spacing_mut().button_padding = vec2(12.0, 5.0);
                            let ep_btn = egui::Button::new(
                                RichText::new("+1 Ep")
                                    .size(12.5)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(Color32::from_rgb(0x1E, 0x29, 0x3B))
                            .stroke(Stroke::new(1.0, Color32::from_rgb(0x33, 0x41, 0x55)))
                            .corner_radius(CornerRadius::same(6));
                            let resp = ui
                                .add_enabled(!at_cap, ep_btn)
                                .on_hover_cursor(CursorIcon::PointingHand);
                            if resp.clicked() {
                                state.current_episode += 1;
                                if state.item.total_episodes > 0 {
                                    state.current_episode =
                                        state.current_episode.min(state.item.total_episodes);
                                }
                            }
                        });
                    });
                });
            }

            // Row 3 — Personal Notes
            ui.add_space(12.0);
            let notes_id = egui::Id::unique("details_personal_notes");
            let notes_focused_prev = ui.data(|d| {
                d.get_temp::<bool>(notes_id.with("was_focused"))
                    .unwrap_or(false)
            });
            let notes_focused_now = ui
                .scope(|ui| {
                    ui.visuals_mut().extreme_bg_color = Color32::from_rgb(0x11, 0x16, 0x1E);
                    ui.visuals_mut().widgets.inactive.bg_stroke =
                        Stroke::new(1.0, Color32::from_rgb(0x26, 0x2F, 0x3D));
                    let notes_resp = ui.add(
                        egui::TextEdit::multiline(&mut state.personal_notes)
                            .id(notes_id)
                            .desired_width(inner_w)
                            .desired_rows(4)
                            .hint_text("Personal Notes"),
                    );
                    notes_resp.has_focus()
                })
                .inner;
            ui.data_mut(|d| d.insert_temp(notes_id.with("was_focused"), notes_focused_now));
            notes_active = notes_focused_now || notes_focused_prev;

            // Row 4 — Full-Width Save Action Row (+ Remove if saved)
            ui.add_space(12.0);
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
                        .size(13.5)
                        .strong()
                        .color(Color32::WHITE),
                )
                .fill(if was_save_hov {
                    Color32::from_rgb(0x63, 0x66, 0xF1)
                } else {
                    Color32::from_rgb(0x1E, 0x25, 0x32)
                })
                .stroke(Stroke::new(
                    1.0,
                    if was_save_hov {
                        Color32::from_rgb(0x63, 0x66, 0xF1)
                    } else {
                        Color32::from_rgb(0x33, 0x41, 0x55)
                    },
                ))
                .corner_radius(CornerRadius::same(8))
                .min_size(vec2(save_w, 36.0));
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
                            .size(13.0)
                            .strong()
                            .color(Color32::from_rgb(0xFC, 0xA5, 0xA5)),
                    )
                    .fill(Color32::from_rgb(0x2A, 0x16, 0x1B))
                    .stroke(Stroke::new(1.0, Color32::from_rgb(0x7F, 0x1D, 0x1D)))
                    .corner_radius(CornerRadius::same(8))
                    .min_size(vec2(rm_width, 36.0));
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

fn cover_uv_rect(ctx: &egui::Context, tid: egui::TextureId, target_rect: Rect) -> Rect {
    let tex_aspect = ctx
        .tex_manager()
        .read()
        .meta(tid)
        .filter(|m| m.resolution[1] > 0)
        .map(|m| m.resolution[0] as f32 / m.resolution[1] as f32)
        .unwrap_or(16.0 / 9.0);
    let rect_aspect = target_rect.width() / target_rect.height().max(1.0);
    if rect_aspect > tex_aspect {
        let v_span = (tex_aspect / rect_aspect).clamp(0.1, 1.0);
        let v_min = (1.0 - v_span) * 0.35;
        Rect::from_min_max(Pos2::new(0.0, v_min), Pos2::new(1.0, v_min + v_span))
    } else {
        let u_span = (rect_aspect / tex_aspect).clamp(0.1, 1.0);
        let u_min = (1.0 - u_span) * 0.5;
        Rect::from_min_max(Pos2::new(u_min, 0.0), Pos2::new(u_min + u_span, 1.0))
    }
}

fn scrim_color_at_fraction(x_frac: f32) -> Color32 {
    let f = x_frac.clamp(0.0, 1.0);
    let alpha = if f <= 0.48 {
        238.0
    } else if f <= 0.68 {
        let t = (f - 0.48) / 0.20;
        238.0 + (135.0 - 238.0) * t
    } else {
        let t = (f - 0.68) / 0.32;
        135.0 + (55.0 - 135.0) * t
    };
    Color32::from_rgba_unmultiplied(15, 20, 28, alpha.round() as u8)
}

fn build_hero_scrim_mesh(rect: Rect, radius: f32) -> Shape {
    let w = rect.width().max(1.0);
    let h = rect.height().max(1.0);
    let r = radius.min(w * 0.5).min(h * 0.5);

    let mut xs = Vec::with_capacity(20);
    let corner_steps = 6usize;
    for i in 0..=corner_steps {
        let theta = std::f32::consts::FRAC_PI_2 * (i as f32 / corner_steps as f32);
        xs.push(rect.left() + r * (1.0 - theta.cos()));
    }
    let mid1 = rect.left() + w * 0.48;
    let mid2 = rect.left() + w * 0.68;
    if mid1 > rect.left() + r && mid1 < rect.right() - r {
        xs.push(mid1);
    }
    if mid2 > rect.left() + r && mid2 < rect.right() - r {
        xs.push(mid2);
    }
    for i in 0..=corner_steps {
        let theta = std::f32::consts::FRAC_PI_2 * (i as f32 / corner_steps as f32);
        xs.push(rect.right() - r * (1.0 - theta.sin()));
    }
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    xs.dedup_by(|a, b| (*a - *b).abs() < 0.05);

    let mut mesh = egui::epaint::Mesh::default();
    for (idx, &x) in xs.iter().enumerate() {
        let dy = if x < rect.left() + r {
            let dx = (rect.left() + r) - x;
            r - (r * r - dx * dx).max(0.0).sqrt()
        } else if x > rect.right() - r {
            let dx = x - (rect.right() - r);
            r - (r * r - dx * dx).max(0.0).sqrt()
        } else {
            0.0
        };
        let top_y = rect.top() + dy;
        let bot_y = rect.bottom() - dy;
        let col = scrim_color_at_fraction((x - rect.left()) / w);
        mesh.colored_vertex(Pos2::new(x, top_y), col);
        mesh.colored_vertex(Pos2::new(x, bot_y), col);
        if idx > 0 {
            let base = ((idx - 1) * 2) as u32;
            mesh.add_triangle(base, base + 1, base + 2);
            mesh.add_triangle(base + 1, base + 3, base + 2);
        }
    }
    Shape::mesh(mesh)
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
            parts.push(format!("~{}m / ep", item.runtime));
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
            assert!(texts.iter().any(|(t, _)| t == "▶  Watch Trailer"));
            assert!(texts.iter().any(|(t, _)| t == "⚡  Watch Now"));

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
    fn quick_watch_tiles_and_five_star_rating_interactions() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();
        let mut cache = test_image_cache();

        // Non-anime -> Net11 & Vidbox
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
        assert!(texts.iter().any(|(t, _)| t == "Netflix"));
        assert!(texts.iter().any(|(t, _)| t == "Amazon Prime Video"));
        assert!(texts.iter().any(|(t, _)| t == "with Ads"));
        assert!(!texts.iter().any(|(t, _)| t == "Rent" || t == "Buy" || t == "Check TMDB Watch Page"));
        assert!(!texts.iter().any(|(t, _)| t == "Anikoto"));
        assert!(!texts.iter().any(|(t, _)| t == "AniWatch"));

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

        // Anime -> Anikoto & AniWatch + Watch Now opens Anikoto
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

        let wn_pos = anime_texts
            .iter()
            .find(|(t, _)| t == "⚡  Watch Now")
            .expect("missing Watch Now button")
            .1
            .center();
        let mut wn_act = None;
        for pressed in [true, false] {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1000.0))),
                    events: vec![
                        Event::PointerMoved(wn_pos),
                        Event::PointerButton {
                            pos: wn_pos,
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
                            &mut anime_state,
                            "Discover",
                            "US",
                            true,
                            &mut cache,
                            &rt,
                            &tx,
                        );
                        if act.is_some() {
                            wn_act = act;
                        }
                    });
                },
            );
            out.textures_delta.clear();
        }
        assert!(matches!(
            wn_act,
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
}
