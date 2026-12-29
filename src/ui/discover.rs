use crate::db::LibraryStatusIndex;
use crate::image_cache::ImageCache;
use crate::media_service::{has_distinct_backdrop, hero_backdrop_identity_key};
use crate::models::{
    format_timestamp, AppEvent, LibraryEntry, MediaCategory, MediaGenre, MediaItem,
    RecommendationShelf, WatchPriority, WatchStatus,
};
use crate::ui::hero_banner::{
    ambient_blur_uv_rect, build_feathered_panoramic_mesh, build_left_cinema_fade_mesh,
    build_top_edge_vignette_mesh, build_vertical_cinema_melt_mesh, classify_hero_banner_mode,
    compute_landscape_cover_uv, compute_panoramic_fit_rect, compute_poster_rect,
    paint_rounded_poster_card, HeroBannerMode,
};
use crate::ui::poster_card::{
    discover_grid_layout, layout_discover_poster_card, paint_discover_poster_card_visual,
    render_status_picker_popup, DeferredDiscoverCard, PosterCardAction, StatusPickerChoice,
    DISCOVER_HOVER_ZOOM_SCALE, TRENDING_ROW_SPACING, TRENDING_SPACING,
};
use crate::ui::theme;
use egui::{
    vec2, Align, Color32, CornerRadius, CursorIcon, Layout, Margin, Pos2, Rect, RichText,
    ScrollArea, Sense, Shape, Stroke, StrokeKind,
};
use std::collections::HashMap;
use std::sync::mpsc;

const HERO_SIDE_PAD: f32 = 36.0;
const SECTION_SIDE_PAD: f32 = 36.0;
const TOP_BAR_CLEARANCE: f32 = 76.0;

pub fn discover_hero_height(viewport_h: f32) -> f32 {
    (viewport_h.max(600.0) * 0.46).clamp(320.0, 440.0)
}

pub enum DiscoverUiAction {
    Refresh,
    LoadMore,
    ClearGenre,
    BrowseGenre(MediaGenre),
    BrowseCategory(MediaCategory),
    OpenSettings,
    SwitchToLibrary,
    OpenDetails(MediaItem),
    SetStatus(MediaItem, WatchStatus),
    SetWatchPriority(MediaItem, WatchPriority),
    RemoveFromLibrary(MediaItem),
    IncrementEpisode {
        imdb_id: String,
        tmdb_id: i64,
        media_type: String,
    },
}

pub struct DiscoverViewState<'a> {
    pub category: MediaCategory,
    pub selected_genre: MediaGenre,
    pub active_query: &'a str,
    pub items: &'a [MediaItem],
    pub watching_entries: &'a [LibraryEntry],
    pub recommendation_shelves: &'a [RecommendationShelf],
    pub hero_index: &'a mut usize,
    pub hovered_card_id: &'a mut Option<String>,
    pub page: u32,
    pub total_pages: u32,
    pub is_loading: bool,
    pub is_loading_more: bool,
    pub error_message: Option<&'a str>,
    pub library_statuses: &'a LibraryStatusIndex,
    pub resolved_hero_backdrops: &'a HashMap<String, Option<String>>,
}

pub fn render_discover_view(
    ui: &mut egui::Ui,
    state: DiscoverViewState<'_>,
    image_cache: &mut ImageCache,
    runtime: &tokio::runtime::Runtime,
    tx: &mpsc::Sender<AppEvent>,
) -> Option<DiscoverUiAction> {
    let mut action: Option<DiscoverUiAction> = None;

    let is_searching = !state.active_query.trim().is_empty();

    let visible_items: Vec<&MediaItem> = state
        .items
        .iter()
        .filter(|item| is_searching || !state.library_statuses.is_completed(item))
        .collect();

    if state.is_loading && visible_items.is_empty() {
        ui.add_space(TOP_BAR_CLEARANCE);
        ui.centered_and_justified(|ui| {
            ui.vertical_centered(|ui| {
                ui.spinner();
                ui.add_space(8.0);
                ui.label(
                    RichText::new("Fetching titles from IMDb...")
                        .size(14.0)
                        .color(theme::TEXT_MUTED),
                );
            });
        });
        return action;
    }

    if state.is_loading_more && visible_items.is_empty() {
        ui.add_space(TOP_BAR_CLEARANCE);
        ui.centered_and_justified(|ui| {
            ui.vertical_centered(|ui| {
                ui.spinner();
                ui.add_space(8.0);
                ui.label(
                    RichText::new("Loading more titles...")
                        .size(14.0)
                        .color(theme::TEXT_MUTED),
                );
            });
        });
        return action;
    }

    ScrollArea::vertical()
        .id_salt("discover_grid_scroll")
        .hscroll(false)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;

            // 1. Stacked / Overlapping Card Deck Hero Carousel (Browse mode only; collapsed during search)
            ui.add_space(TOP_BAR_CLEARANCE);
            let show_hero = !is_searching && !visible_items.is_empty();
            if show_hero {
                let hero_count = visible_items.len().min(5);
                if *state.hero_index >= hero_count {
                    *state.hero_index = 0;
                }
                let hero_items = &visible_items[..hero_count];
                let hero_item = hero_items[*state.hero_index];
                let saved_status = state.library_statuses.get_for_item(hero_item);

                if let Some(hero_act) = render_stacked_hero_deck(
                    ui,
                    hero_items,
                    *state.hero_index,
                    saved_status,
                    state.hero_index,
                    state.resolved_hero_backdrops,
                    image_cache,
                    runtime,
                    tx,
                ) {
                    action = Some(hero_act);
                }
            }

            // 2. Shelves & Grid Container (36.0px side margins)
            egui::Frame::new()
                .fill(Color32::TRANSPARENT)
                .inner_margin(Margin {
                    left: SECTION_SIDE_PAD as i8,
                    right: SECTION_SIDE_PAD as i8,
                    top: if show_hero { 20 } else { 10 },
                    bottom: 24,
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 0.0;

                    if let Some(err) = state.error_message {
                        render_error_banner(ui, err, &mut action);
                        ui.add_space(16.0);
                    }

                    // 2a. Sleek "Continue Watching" Shelf (when not searching and watching items exist)
                    if !is_searching {
                        let cw_entries: Vec<&LibraryEntry> = state
                            .watching_entries
                            .iter()
                            .filter(|e| {
                                state.category == MediaCategory::All
                                    || e.badge_category() == state.category
                            })
                            .collect();
                        if !cw_entries.is_empty() {
                            if let Some(cw_act) = render_continue_watching_row(
                                ui,
                                &cw_entries,
                                image_cache,
                                runtime,
                                tx,
                            ) {
                                action = Some(cw_act);
                            }
                            ui.add_space(26.0);
                        }
                    }

                    // 2a-bis. "Because You're Watching [Title] · [Genre]" Recommendation Shelves
                    if !is_searching && state.selected_genre == MediaGenre::All {
                        for shelf in state.recommendation_shelves {
                            let visible_shelf_items: Vec<&MediaItem> = shelf
                                .items
                                .iter()
                                .filter(|item| !state.library_statuses.is_completed(item))
                                .collect();
                            if visible_shelf_items.is_empty() {
                                continue;
                            }

                            if let Some(rec_act) = render_recommendation_shelf_row(
                                ui,
                                shelf,
                                &visible_shelf_items,
                                state.hovered_card_id,
                                state.library_statuses,
                                image_cache,
                                runtime,
                                tx,
                            ) {
                                action = Some(rec_act);
                            }
                            ui.add_space(26.0);
                        }
                    }

                    // 2b. Clean "Trending This Week" Header (NO Refresh button)
                    ui.horizontal(|ui| {
                        let heading = discover_heading(
                            state.active_query,
                            state.category,
                            state.selected_genre,
                        );
                        ui.label(
                            RichText::new(heading)
                                .size(17.0)
                                .strong()
                                .color(theme::TEXT_PRIMARY),
                        );

                        if state.is_loading {
                            ui.add_space(6.0);
                            ui.spinner();
                        }

                        if state.selected_genre != MediaGenre::All {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let clear_btn = egui::Button::new(
                                    RichText::new("Clear Genre")
                                        .size(12.0)
                                        .color(theme::TEXT_MUTED),
                                )
                                .fill(theme::BG_ELEVATED)
                                .stroke(Stroke::new(1.0, theme::BORDER_CARD))
                                .corner_radius(CornerRadius::same(13));
                                if ui.add(clear_btn).clicked() {
                                    action = Some(DiscoverUiAction::ClearGenre);
                                }
                            });
                        }
                    });

                    ui.add_space(12.0);

                    if visible_items.is_empty() && state.error_message.is_none() {
                        render_empty_state(
                            ui,
                            state.page,
                            state.total_pages,
                            &mut action,
                        );
                        return;
                    }

                    // 2c. 6-Column "Trending This Week" Grid (24.0px col / 26.0px row gap) + floating right-edge chevron
                    let grid_w = ui.available_width();
                    let (cols, card_w, use_strip) = discover_grid_layout(grid_w);
                    let mut first_row_rect: Option<Rect> = None;

                    if use_strip {
                        let strip_resp = show_hidden_hscroll_shelf(
                            ui,
                            ScrollArea::horizontal().id_salt("trending_narrow_strip"),
                            |ui| {
                                let mut deferred_cards: Vec<DeferredDiscoverCard<'_>> = Vec::new();
                                ui.add_space(12.0);
                                ui.horizontal_top(|ui| {
                                    ui.add_space(6.0);
                                    ui.spacing_mut().item_spacing =
                                        vec2(TRENDING_SPACING, 0.0);
                                    for &item in &visible_items {
                                        let saved_status =
                                            state.library_statuses.get_for_item(item);
                                        let saved_priority =
                                            state.library_statuses.get_priority_for_item(item);
                                        let salt = format!("disc_{}", item.unique_key());
                                        let card_origin = ui.cursor().min;
                                        let (card_act, deferred) = layout_discover_poster_card(
                                            ui,
                                            &salt,
                                            card_w,
                                            item,
                                            saved_status,
                                            saved_priority,
                                            state.hovered_card_id,
                                            image_cache,
                                            runtime,
                                            tx,
                                        );
                                        if let Some(act) = card_act {
                                            map_card_action(item, act, &mut action);
                                        }
                                        if let Some(d) = deferred {
                                            deferred_cards.push(d);
                                        } else if is_searching
                                            && let Some(status) = saved_status
                                        {
                                            let card_h = (card_w * 1.5).round();
                                            let base_rect = Rect::from_min_size(
                                                card_origin,
                                                vec2(card_w, card_h),
                                            );
                                            paint_search_status_pill(ui, base_rect, 0.0, status);
                                        }
                                    }
                                    ui.add_space(6.0);
                                });
                                deferred_cards.sort_by(|a, b| a.hover_t.total_cmp(&b.hover_t));
                                for d in deferred_cards {
                                    paint_discover_poster_card_visual(
                                        ui,
                                        &d.id_salt,
                                        d.base_rect,
                                        d.item,
                                        d.hover_t,
                                        d.this_active,
                                        image_cache,
                                        runtime,
                                        tx,
                                    );
                                    if is_searching
                                        && let Some(status) =
                                            state.library_statuses.get_for_item(d.item)
                                    {
                                        paint_search_status_pill(
                                            ui,
                                            d.base_rect,
                                            d.hover_t,
                                            status,
                                        );
                                    }
                                }
                                ui.add_space(12.0);
                            });
                        first_row_rect = Some(strip_resp.inner_rect);
                    } else {
                        let mut deferred_cards: Vec<DeferredDiscoverCard<'_>> = Vec::new();
                        ui.scope(|ui| {
                            ui.spacing_mut().item_spacing = vec2(TRENDING_SPACING, 0.0);
                            for (row_idx, chunk) in visible_items.chunks(cols).enumerate() {
                                if row_idx > 0 {
                                    ui.add_space(TRENDING_ROW_SPACING);
                                }
                                let row_resp = ui.horizontal_top(|ui| {
                                    for &item in chunk {
                                        let saved_status =
                                            state.library_statuses.get_for_item(item);
                                        let saved_priority =
                                            state.library_statuses.get_priority_for_item(item);
                                        let salt = format!("disc_{}", item.unique_key());
                                        let card_origin = ui.cursor().min;
                                        let (card_act, deferred) = layout_discover_poster_card(
                                            ui,
                                            &salt,
                                            card_w,
                                            item,
                                            saved_status,
                                            saved_priority,
                                            state.hovered_card_id,
                                            image_cache,
                                            runtime,
                                            tx,
                                        );
                                        if let Some(act) = card_act {
                                            map_card_action(item, act, &mut action);
                                        }
                                        if let Some(d) = deferred {
                                            deferred_cards.push(d);
                                        } else if is_searching
                                            && let Some(status) = saved_status
                                        {
                                            let card_h = (card_w * 1.5).round();
                                            let base_rect = Rect::from_min_size(
                                                card_origin,
                                                vec2(card_w, card_h),
                                            );
                                            paint_search_status_pill(ui, base_rect, 0.0, status);
                                        }
                                    }
                                });
                                if row_idx == 0 {
                                    first_row_rect = Some(row_resp.response.rect);
                                }
                            }
                        });
                        deferred_cards.sort_by(|a, b| a.hover_t.total_cmp(&b.hover_t));
                        for d in deferred_cards {
                            paint_discover_poster_card_visual(
                                ui,
                                &d.id_salt,
                                d.base_rect,
                                d.item,
                                d.hover_t,
                                d.this_active,
                                image_cache,
                                runtime,
                                tx,
                            );
                            if is_searching
                                && let Some(status) =
                                    state.library_statuses.get_for_item(d.item)
                            {
                                paint_search_status_pill(ui, d.base_rect, d.hover_t, status);
                            }
                        }
                    }

                    // Subtle translucent diamond/chevron next-page button floating at right edge of poster row
                    if state.page < state.total_pages
                        && !visible_items.is_empty()
                        && let Some(row_rect) = first_row_rect
                    {
                        let btn_size = 32.0_f32;
                        let poster_mid_y = row_rect.top() + (card_w * 1.5) * 0.5;
                        let chevron_rect = Rect::from_center_size(
                            Pos2::new(row_rect.right() - 6.0, poster_mid_y.min(row_rect.center().y)),
                            vec2(btn_size, btn_size),
                        );
                        let mut chev_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(chevron_rect)
                                .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
                        );
                        let chev_resp = chev_ui
                            .allocate_rect(chevron_rect, Sense::click())
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text("Load more titles");

                        let c = chevron_rect.center();
                        let half = btn_size * 0.48;
                        let diamond = vec![
                            Pos2::new(c.x, c.y - half),
                            Pos2::new(c.x + half, c.y),
                            Pos2::new(c.x, c.y + half),
                            Pos2::new(c.x - half, c.y),
                        ];
                        let fill = if chev_resp.hovered() {
                            Color32::from_rgba_unmultiplied(38, 46, 62, 230)
                        } else {
                            Color32::from_rgba_unmultiplied(22, 27, 36, 205)
                        };
                        let stroke_col = if chev_resp.hovered() {
                            theme::BORDER_HOVER
                        } else {
                            theme::FROST_GLASS_STROKE
                        };
                        chev_ui.painter().add(Shape::convex_polygon(
                            diamond,
                            fill,
                            Stroke::new(1.0, stroke_col),
                        ));
                        chev_ui.painter().text(
                            c,
                            egui::Align2::CENTER_CENTER,
                            "›",
                            egui::FontId::new(17.0, egui::FontFamily::Proportional),
                            Color32::WHITE,
                        );

                        if chev_resp.clicked() && !state.is_loading_more {
                            action = Some(DiscoverUiAction::LoadMore);
                        }
                    }

                    if state.is_loading_more {
                        ui.add_space(16.0);
                        ui.vertical_centered(|ui| {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(
                                    RichText::new("Loading more titles...")
                                        .color(theme::TEXT_MUTED),
                                );
                            });
                        });
                    }
                });
        });

    action
}

fn paint_search_status_pill(
    ui: &egui::Ui,
    base_rect: Rect,
    hover_t: f32,
    status: WatchStatus,
) {
    let eased = theme::ease_out_cubic(hover_t);
    let scale = 1.0 + (DISCOVER_HOVER_ZOOM_SCALE - 1.0) * eased;
    let draw_rect = Rect::from_center_size(base_rect.center(), base_rect.size() * scale);

    let (fill_bg, border_col, text_col) = theme::status_pill_colors(status);
    let label = status.as_str();
    let font_size = (10.5 * scale).clamp(9.5, 12.5);
    let pad_x = 7.0 * scale;
    let pad_y = 3.0 * scale;
    let inset = 8.0 * scale;

    let painter = ui
        .painter()
        .with_clip_rect(draw_rect.intersect(ui.clip_rect()));
    let galley = painter.layout_no_wrap(
        label.to_string(),
        egui::FontId::new(font_size, egui::FontFamily::Proportional),
        text_col,
    );
    let pill_w = galley.size().x + pad_x * 2.0;
    let pill_h = galley.size().y + pad_y * 2.0;
    let pill_rect = Rect::from_min_size(
        Pos2::new(draw_rect.right() - inset - pill_w, draw_rect.top() + inset),
        vec2(pill_w, pill_h),
    );
    let rounding = CornerRadius::same((pill_h * 0.5).round() as u8);

    let bg = Color32::from_rgba_unmultiplied(fill_bg.r(), fill_bg.g(), fill_bg.b(), 230);
    let border = Color32::from_rgba_unmultiplied(
        border_col.r(),
        border_col.g(),
        border_col.b(),
        235,
    );
    painter.rect(
        pill_rect,
        rounding,
        bg,
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );
    painter.text(
        pill_rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::new(font_size, egui::FontFamily::Proportional),
        text_col,
    );
}

fn map_card_action(
    item: &MediaItem,
    card_act: PosterCardAction,
    action: &mut Option<DiscoverUiAction>,
) {
    match card_act {
        PosterCardAction::OpenDetails => {
            *action = Some(DiscoverUiAction::OpenDetails(item.clone()));
        }
        PosterCardAction::SetStatus(st) => {
            *action = Some(DiscoverUiAction::SetStatus(item.clone(), st));
        }
        PosterCardAction::SetWatchPriority(p) => {
            *action = Some(DiscoverUiAction::SetWatchPriority(item.clone(), p));
        }
        PosterCardAction::RemoveFromLibrary => {
            *action = Some(DiscoverUiAction::RemoveFromLibrary(item.clone()));
        }
        PosterCardAction::IncrementEpisode => {}
    }
}

fn discover_heading(
    active_query: &str,
    category: MediaCategory,
    selected_genre: MediaGenre,
) -> String {
    if active_query.trim().is_empty() {
        if selected_genre == MediaGenre::All {
            match category {
                MediaCategory::All => "Trending This Week".to_string(),
                MediaCategory::Movies => "Popular Movies".to_string(),
                MediaCategory::WebSeries => "Popular Web Series".to_string(),
                MediaCategory::Anime => "Popular Anime".to_string(),
            }
        } else {
            let genre_label = selected_genre.label();
            match category {
                MediaCategory::All => format!("Trending · {genre_label}"),
                MediaCategory::Movies => format!("Trending Movies · {genre_label}"),
                MediaCategory::WebSeries => format!("Web Series · {genre_label}"),
                MediaCategory::Anime => format!("Anime · {genre_label}"),
            }
        }
    } else if selected_genre == MediaGenre::All {
        format!(
            "Search: \"{}\" · {}",
            active_query.trim(),
            category.label()
        )
    } else {
        format!(
            "Results for '{}' · {} · {}",
            active_query.trim(),
            category.label(),
            selected_genre.label()
        )
    }
}

fn paint_peeking_card(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    rect: Rect,
    radius: u8,
    item: &MediaItem,
    scrim_alpha: u8,
    border_alpha: u8,
    image_cache: &mut ImageCache,
    runtime: &tokio::runtime::Runtime,
    tx: &mpsc::Sender<AppEvent>,
) {
    let rounding = CornerRadius::same(radius);
    ui.painter()
        .rect_filled(rect, rounding, Color32::from_rgb(0x0F, 0x14, 0x1D));

    let poster_trimmed = item.poster_path.trim();
    let backdrop_trimmed = item.backdrop_path.trim();
    let art_src = if !poster_trimmed.is_empty() {
        poster_trimmed
    } else {
        backdrop_trimmed
    };
    if !art_src.is_empty() {
        let tid_opt = image_cache
            .get_cached("w500", art_src)
            .or_else(|| image_cache.get_or_request(ctx, "w342", art_src, runtime, tx));
        if let Some(tid) = tid_opt {
            let full_uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
            ui.painter().add(Shape::Rect(
                egui::epaint::RectShape::filled(rect, rounding, Color32::WHITE)
                    .with_texture(tid, full_uv),
            ));
        }
    }

    ui.painter().rect_filled(
        rect,
        rounding,
        Color32::from_rgba_unmultiplied(8, 10, 15, scrim_alpha),
    );
    ui.painter().rect_stroke(
        rect,
        rounding,
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, border_alpha)),
        StrokeKind::Inside,
    );
}

#[derive(Clone, Copy, Debug)]
struct HeroDeckAnimState {
    from_idx: usize,
    to_idx: usize,
    from_source_rect: Option<Rect>,
    forward: bool,
    started_at: std::time::Instant,
}

#[derive(Clone, Copy, Debug)]
struct HeroAutoplayState {
    last_idx: usize,
    last_count: usize,
    last_advance_at: std::time::Instant,
}

#[allow(clippy::too_many_arguments)]
fn paint_hero_banner_surface(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    rect: Rect,
    rounding: CornerRadius,
    item: &MediaItem,
    content_w: f32,
    shadow_alpha: u8,
    resolved_hero_backdrops: &HashMap<String, Option<String>>,
    image_cache: &mut ImageCache,
    runtime: &tokio::runtime::Runtime,
    tx: &mpsc::Sender<AppEvent>,
) {
    let active_shadow = egui::epaint::Shadow {
        offset: [8, 10],
        blur: 26,
        spread: 0,
        color: Color32::from_rgba_unmultiplied(0, 0, 0, shadow_alpha),
    };
    ui.painter()
        .add(Shape::Rect(active_shadow.as_shape(rect, rounding)));
    ui.painter()
        .rect_filled(rect, rounding, theme::BG_WINDOW);

    let key = hero_backdrop_identity_key(item);
    let resolved_bg: Option<&str> = match resolved_hero_backdrops.get(&key) {
        Some(Some(url)) => Some(url.as_str()),
        Some(None) => None,
        None => has_distinct_backdrop(&item.backdrop_path, &item.poster_path)
            .then_some(item.backdrop_path.trim()),
    };

    let mut painted_mode = HeroBannerMode::PortraitAmbientBlur;
    let mut painted_bg = false;

    if let Some(bg_url) = resolved_bg {
        let bg_tex = image_cache
            .get_or_request_with_size(ctx, "w1280", bg_url, runtime, tx)
            .or_else(|| image_cache.get_cached_with_size("banner", bg_url))
            .or_else(|| image_cache.get_cached_with_size("w780", bg_url));

        if let Some(cached) = bg_tex {
            match classify_hero_banner_mode(cached.size.x, cached.size.y, false) {
                HeroBannerMode::LandscapeFill => {
                    let cover_uv = compute_landscape_cover_uv(cached.size, rect, 0.58, 0.25);
                    ui.painter().add(Shape::Rect(
                        egui::epaint::RectShape::filled(rect, rounding, Color32::WHITE)
                            .with_texture(cached.id, cover_uv),
                    ));
                    painted_mode = HeroBannerMode::LandscapeFill;
                    painted_bg = true;
                }
                HeroBannerMode::PanoramicFitWithAmbient => {
                    if let Some(amb_tid) =
                        image_cache.get_or_request_ambient_blur(ctx, "w1280", bg_url, runtime, tx)
                    {
                        ui.painter().add(Shape::Rect(
                            egui::epaint::RectShape::filled(rect, rounding, Color32::WHITE)
                                .with_texture(amb_tid, ambient_blur_uv_rect()),
                        ));
                    }
                    let pano_rect = compute_panoramic_fit_rect(cached.size, rect, 0.86);
                    let clip_painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
                    clip_painter.add(build_feathered_panoramic_mesh(pano_rect, cached.id));
                    painted_mode = HeroBannerMode::PanoramicFitWithAmbient;
                    painted_bg = true;
                }
                HeroBannerMode::PortraitAmbientBlur => {}
            }
        }
    }

    if !painted_bg {
        let poster_trimmed = item.poster_path.trim();
        if !poster_trimmed.is_empty() {
            if let Some(amb_tid) =
                image_cache.get_or_request_ambient_blur(ctx, "w500", poster_trimmed, runtime, tx)
            {
                ui.painter().add(Shape::Rect(
                    egui::epaint::RectShape::filled(rect, rounding, Color32::WHITE)
                        .with_texture(amb_tid, ambient_blur_uv_rect()),
                ));
            }
        }
    }

    let radius_f = rounding.nw as f32;
    ui.painter()
        .add(build_top_edge_vignette_mesh(rect, radius_f, theme::BG_WINDOW));
    ui.painter()
        .add(build_left_cinema_fade_mesh(rect, radius_f, theme::BG_WINDOW));
    ui.painter().add(build_vertical_cinema_melt_mesh(
        rect,
        radius_f,
        theme::BG_WINDOW,
        232,
    ));

    // In PortraitAmbientBlur mode, frame the complete uncropped 2:3 mini poster in the right showcase zone
    if painted_mode == HeroBannerMode::PortraitAmbientBlur {
        let poster_trimmed = item.poster_path.trim();
        let left_guard = rect.left() + 26.0 + content_w + 24.0;
        let right_guard = rect.right() - 28.0;
        let showcase_w = (right_guard - left_guard).max(0.0);
        if showcase_w >= 110.0 && !poster_trimmed.is_empty() {
            let poster_tex = image_cache
                .get_or_request_with_size(ctx, "w500", poster_trimmed, runtime, tx)
                .or_else(|| image_cache.get_cached_with_size("w342", poster_trimmed));
            let poster_aspect = poster_tex.map(|t| t.size.x / t.size.y.max(1.0));
            let (mut pw, mut ph) = compute_poster_rect(rect.height(), poster_aspect, 310.0, 160.0);
            if pw > showcase_w {
                let ratio = (pw / ph.max(1.0)).clamp(0.62, 0.72);
                pw = showcase_w.floor();
                ph = (pw / ratio).round();
            }
            let cx = left_guard + showcase_w * 0.5;
            let cy = rect.top() + (rect.height() - 36.0) * 0.5;
            let poster_rect = Rect::from_center_size(Pos2::new(cx, cy), vec2(pw, ph));
            let mut poster_ui = ui.new_child(egui::UiBuilder::new().max_rect(rect));
            poster_ui.set_clip_rect(rect.intersect(ui.clip_rect()));
            paint_rounded_poster_card(&mut poster_ui, poster_rect, CornerRadius::same(12), poster_tex);
        }
    }

    ui.painter().rect_stroke(
        rect,
        rounding,
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 36)),
        StrokeKind::Inside,
    );
}

fn render_hero_text_overlay(content_ui: &mut egui::Ui, item: &MediaItem, rank_idx: usize) {
    // 3. Real Synopsis (13.5px #CBD5E1, max 2 wrapped lines with ellipsis)
    let synopsis_text = if !item.overview.trim().is_empty() {
        item.overview.trim()
    } else if !item.tagline.trim().is_empty() {
        item.tagline.trim()
    } else {
        ""
    };
    if !synopsis_text.is_empty() {
        let mut synopsis_job = std::sync::Arc::unwrap_or_clone(
            egui::WidgetText::from(
                RichText::new(synopsis_text)
                    .size(13.5)
                    .color(theme::TEXT_HERO_EYEBROW),
            )
            .into_layout_job(
                content_ui.style(),
                egui::FontSelection::Default,
                Align::TOP,
            ),
        );
        synopsis_job.wrap.max_rows = 2;
        synopsis_job.wrap.break_anywhere = false;
        content_ui.add(egui::Label::new(synopsis_job).wrap().selectable(false));
    } else {
        content_ui.add_space(18.0);
    }

    content_ui.add_space(8.0);

    // 2. Hero Title (34.0px bold #FFFFFF, max 2 lines)
    let mut title_job = std::sync::Arc::unwrap_or_clone(
        egui::WidgetText::from(
            RichText::new(&item.title)
                .size(34.0)
                .strong()
                .color(Color32::WHITE),
        )
        .into_layout_job(
            content_ui.style(),
            egui::FontSelection::Default,
            Align::TOP,
        ),
    );
    title_job.wrap.max_rows = 2;
    content_ui.add(egui::Label::new(title_job).wrap().selectable(false));

    content_ui.add_space(6.0);

    // 1. Eyebrow Metadata (11.5px bold)
    content_ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 2.0);
        let cat_upper = match item.badge_category() {
            MediaCategory::Movies => "MOVIE",
            MediaCategory::WebSeries => "WEB SERIES",
            MediaCategory::Anime => "ANIME",
            MediaCategory::All => "FEATURED",
        };
        let mut prefix_parts = vec![format!("#{} TRENDING", rank_idx + 1), cat_upper.to_string()];
        if !item.release_year.trim().is_empty() {
            prefix_parts.push(item.release_year.trim().to_string());
        }
        let prefix = if item.primary_rating().is_some() {
            format!("{}  •", prefix_parts.join("  •  "))
        } else {
            prefix_parts.join("  •  ")
        };

        ui.label(
            RichText::new(prefix)
                .size(11.5)
                .strong()
                .color(theme::TEXT_HERO_EYEBROW),
        );

        if let Some((source, rating)) = item.primary_rating() {
            let src_lbl = if source == "IMDb" { "IMDb" } else { "TMDB" };
            ui.label(
                RichText::new(format!("★ {:.1} {}", rating, src_lbl))
                    .size(11.5)
                    .strong()
                    .color(theme::GOLD_RATING),
            );
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn render_stacked_hero_deck(
    ui: &mut egui::Ui,
    hero_items: &[&MediaItem],
    hero_idx: usize,
    saved_status: Option<WatchStatus>,
    hero_index_mut: &mut usize,
    resolved_hero_backdrops: &HashMap<String, Option<String>>,
    image_cache: &mut ImageCache,
    runtime: &tokio::runtime::Runtime,
    tx: &mpsc::Sender<AppEvent>,
) -> Option<DiscoverUiAction> {
    let mut action: Option<DiscoverUiAction> = None;
    let ctx = ui.ctx().clone();
    let hero_count = hero_items.len();
    let prev_idx = hero_idx;
    let anim_id = egui::Id::unique("discover_hero_deck_anim");
    let now = std::time::Instant::now();
    let is_snapshot = ctx
        .data(|d| d.get_temp::<bool>(egui::Id::unique("page_slide_outgoing_active")))
        .unwrap_or(false);

    let hero_h = discover_hero_height(ctx.viewport_rect().height());
    let avail_w = ui.available_width().max(320.0);
    let (outer_rect, _) = ui.allocate_exact_size(vec2(avail_w, hero_h), Sense::hover());
    let row_w = (avail_w - HERO_SIDE_PAD * 2.0).max(640.0).min(avail_w);
    let row_left = outer_rect.left() + ((avail_w - row_w) * 0.5).max(0.0);
    let row_rect = Rect::from_min_size(Pos2::new(row_left, outer_rect.top()), vec2(row_w, hero_h));

    let active_w = if hero_count == 1 {
        row_rect.width()
    } else {
        (row_rect.width() * 0.78).max(520.0).min(row_rect.width())
    };
    let active_rect = Rect::from_min_size(row_rect.min, vec2(active_w, row_rect.height()));
    let content_w = (active_rect.width() * 0.54).clamp(270.0, 440.0);

    let peek_count = (hero_count.saturating_sub(1)).min(4);
    let remaining_w = (row_rect.right() - active_rect.right()).max(120.0);
    let peek_step = remaining_w / (peek_count.max(1) as f32);

    struct PeekCard<'a> {
        k: usize,
        target_idx: usize,
        item: &'a MediaItem,
        rect: Rect,
        exposed_left: f32,
        radius: u8,
        scrim_alpha: u8,
        border_alpha: u8,
    }

    let mut peek_cards: Vec<PeekCard<'_>> = Vec::with_capacity(peek_count);
    for k in 1..=peek_count {
        let (height_scale, radius, scrim_alpha, border_alpha) = match k {
            1 => (0.93, 15, 42, 46),
            2 => (0.86, 14, 76, 38),
            3 => (0.79, 13, 110, 30),
            _ => (0.72, 12, 144, 24),
        };
        let target_idx = (hero_idx + k) % hero_count;
        let card_h = row_rect.height() * height_scale;
        let card_w = (card_h * 0.64).max(peek_step + 32.0);
        let card_right = if k == peek_count {
            row_rect.right()
        } else {
            active_rect.right() + peek_step * (k as f32)
        };
        let card_rect = Rect::from_min_size(
            Pos2::new(card_right - card_w, row_rect.center().y - card_h * 0.5),
            vec2(card_w, card_h),
        );
        let exposed_left = if k == 1 {
            active_rect.right()
        } else {
            active_rect.right() + peek_step * ((k - 1) as f32)
        };
        peek_cards.push(PeekCard {
            k,
            target_idx,
            item: hero_items[target_idx],
            rect: card_rect,
            exposed_left,
            radius,
            scrim_alpha,
            border_alpha,
        });
    }

    let card1_rect = peek_cards.first().map(|c| c.rect);
    let card2_rect = peek_cards.get(1).map(|c| c.rect);

    // Check active 300ms transition state
    let active_anim = if is_snapshot {
        None
    } else {
        ctx.data(|d| d.get_temp::<HeroDeckAnimState>(anim_id))
            .and_then(|anim| {
                if anim.to_idx != hero_idx
                    || anim.from_idx >= hero_count
                    || anim.to_idx >= hero_count
                    || anim.from_idx == anim.to_idx
                {
                    ctx.data_mut(|d| d.remove::<HeroDeckAnimState>(anim_id));
                    None
                } else {
                    let raw_t = (now
                        .saturating_duration_since(anim.started_at)
                        .as_secs_f32()
                        / 0.30)
                        .clamp(0.0, 1.0);
                    if raw_t >= 1.0 {
                        ctx.data_mut(|d| d.remove::<HeroDeckAnimState>(anim_id));
                        None
                    } else {
                        ctx.request_repaint();
                        Some((anim, theme::ease_out_cubic(raw_t)))
                    }
                }
            })
    };

    let (fg_clip_rect, fg_item, fg_ui_opacity) = if let Some((anim, eased)) = active_anim {
        let mut deck_ui = ui.new_child(egui::UiBuilder::new().max_rect(row_rect));
        deck_ui.set_clip_rect(row_rect);

        // Layer 1 (Lowest Z-Order): Trailing stack cards advancing
        for spec in peek_cards.iter().skip(2).rev() {
            paint_peeking_card(
                &mut deck_ui,
                &ctx,
                spec.rect,
                spec.radius,
                spec.item,
                spec.scrim_alpha,
                spec.border_alpha,
                image_cache,
                runtime,
                tx,
            );
        }
        if let Some(c2_rect) = card2_rect {
            let new_card2_idx = (anim.to_idx + 2) % hero_count;
            let mut c2_ui = deck_ui.new_child(egui::UiBuilder::new().max_rect(row_rect));
            c2_ui.set_clip_rect(row_rect);
            c2_ui.multiply_opacity(eased);
            let card_shadow = egui::epaint::Shadow {
                offset: [6, 8],
                blur: 18,
                spread: 0,
                color: Color32::from_rgba_unmultiplied(
                    0,
                    0,
                    0,
                    ((140.0 * eased).round() as u8).min(140),
                ),
            };
            c2_ui
                .painter()
                .add(Shape::Rect(card_shadow.as_shape(c2_rect, CornerRadius::same(14))));
            paint_peeking_card(
                &mut c2_ui,
                &ctx,
                c2_rect,
                14,
                hero_items[new_card2_idx],
                76,
                38,
                image_cache,
                runtime,
                tx,
            );
        }
        if let Some(c1_rect) = card1_rect {
            let new_card1_idx = (anim.to_idx + 1) % hero_count;
            let from_c2 = card2_rect.unwrap_or(c1_rect);
            let c1_anim_rect = Rect::from_min_max(
                from_c2.min.lerp(c1_rect.min, eased),
                from_c2.max.lerp(c1_rect.max, eased),
            );
            let c1_radius = (14.0 + (15.0 - 14.0) * eased).round() as u8;
            let c1_scrim = (128.0 + (52.0 - 128.0) * eased).round() as u8;
            let c1_border = (38.0 + (46.0 - 38.0) * eased).round() as u8;
            let card_shadow = egui::epaint::Shadow {
                offset: [6, 8],
                blur: 18,
                spread: 0,
                color: Color32::from_rgba_unmultiplied(0, 0, 0, 140),
            };
            deck_ui.painter().add(Shape::Rect(
                card_shadow.as_shape(c1_anim_rect, CornerRadius::same(c1_radius)),
            ));
            paint_peeking_card(
                &mut deck_ui,
                &ctx,
                c1_anim_rect,
                c1_radius,
                hero_items[new_card1_idx],
                c1_scrim,
                c1_border,
                image_cache,
                runtime,
                tx,
            );
        }

        // Keep peek cards interactive at their exposed regions during animation
        for spec in peek_cards.iter().rev() {
            let exposed = Rect::from_min_max(
                Pos2::new(spec.exposed_left.max(spec.rect.left()), spec.rect.top()),
                spec.rect.max,
            );
            if exposed.width() > 2.0 && exposed.height() > 2.0 {
                let resp = ui
                    .interact(
                        exposed,
                        ui.make_persistent_id(("hero_peek_card", spec.k)),
                        Sense::click(),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(&spec.item.title);
                if resp.clicked() {
                    *hero_index_mut = spec.target_idx;
                }
            }
        }

        // Layer 2 (Middle Z-Order): Incoming selected banner zooming up into active_rect
        let start_rect = anim.from_source_rect.unwrap_or_else(|| {
            Rect::from_center_size(active_rect.center(), active_rect.size() * 0.90)
        });
        let zoom_rect = Rect::from_min_max(
            start_rect.min.lerp(active_rect.min, eased),
            start_rect.max.lerp(active_rect.max, eased),
        );
        let zoom_radius = (15.0 + (16.0 - 15.0) * eased).round() as u8;
        let zoom_shadow_alpha = (140.0 + (200.0 - 140.0) * eased).round() as u8;
        let mut zoom_surface_ui = deck_ui.new_child(egui::UiBuilder::new().max_rect(row_rect));
        zoom_surface_ui.set_clip_rect(zoom_rect.intersect(row_rect));
        paint_hero_banner_surface(
            &mut zoom_surface_ui,
            &ctx,
            zoom_rect,
            CornerRadius::same(zoom_radius),
            hero_items[anim.to_idx],
            content_w,
            zoom_shadow_alpha,
            resolved_hero_backdrops,
            image_cache,
            runtime,
            tx,
        );

        let fg_opacity = ((eased - 0.20) / 0.80).clamp(0.001, 1.0);
        (zoom_rect.intersect(row_rect), hero_items[anim.to_idx], fg_opacity)
    } else {
        // Static resting paint order: k = peek_count down to 1, then active_rect
        for spec in peek_cards.iter().rev() {
            let card_shadow = egui::epaint::Shadow {
                offset: [6, 8],
                blur: 18,
                spread: 0,
                color: Color32::from_rgba_unmultiplied(0, 0, 0, 140),
            };
            ui.painter().add(Shape::Rect(
                card_shadow.as_shape(spec.rect, CornerRadius::same(spec.radius)),
            ));
            paint_peeking_card(
                ui,
                &ctx,
                spec.rect,
                spec.radius,
                spec.item,
                spec.scrim_alpha,
                spec.border_alpha,
                image_cache,
                runtime,
                tx,
            );

            let exposed = Rect::from_min_max(
                Pos2::new(spec.exposed_left.max(spec.rect.left()), spec.rect.top()),
                spec.rect.max,
            );
            if exposed.width() > 2.0 && exposed.height() > 2.0 {
                let resp = ui
                    .interact(
                        exposed,
                        ui.make_persistent_id(("hero_peek_card", spec.k)),
                        Sense::click(),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(&spec.item.title);
                if resp.clicked() {
                    *hero_index_mut = spec.target_idx;
                }
            }
        }

        paint_hero_banner_surface(
            ui,
            &ctx,
            active_rect,
            CornerRadius::same(16),
            hero_items[hero_idx],
            content_w,
            200,
            resolved_hero_backdrops,
            image_cache,
            runtime,
            tx,
        );
        (active_rect, hero_items[hero_idx], 1.0)
    };

    // Foreground Metadata, Title, Synopsis & Capsule Buttons (laid out in active_rect so text never squashes)
    let item = fg_item;
    let content_rect = Rect::from_min_max(
        Pos2::new(active_rect.left() + 26.0, active_rect.top() + 26.0),
        Pos2::new(
            (active_rect.left() + 26.0 + content_w).min(active_rect.right() - 26.0),
            active_rect.bottom() - 26.0,
        ),
    );

    let mut action_row_center_y: Option<f32> = None;

    if content_rect.width() > 160.0 && content_rect.height() > 90.0 {
        let mut content_ui = ui.new_child(
            egui::UiBuilder::new()
                .scope_id(ui.make_persistent_id("hero_deck_content"))
                .max_rect(content_rect)
                .layout(Layout::bottom_up(Align::LEFT)),
        );
        if fg_ui_opacity < 1.0 {
            content_ui.set_clip_rect(fg_clip_rect);
            content_ui.multiply_opacity(fg_ui_opacity);
        }
        content_ui.spacing_mut().item_spacing = vec2(6.0, 0.0);

        // 4. Hero Action Buttons (bottommost, anchored above fg_rect.bottom(), explicit 44x44 circular icons)
        let mut details_center_y: Option<f32> = None;
        let btn_diam = 44.0_f32;
        let btn_r = btn_diam * 0.5;
        let action_row_resp = content_ui
            .allocate_ui_with_layout(
                vec2(content_rect.width(), btn_diam),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing = vec2(12.0, 0.0);

                    // Left: Solid Gold Play / View Details Circle (44x44)
                    let (details_rect, details_resp) =
                        ui.allocate_exact_size(vec2(btn_diam, btn_diam), Sense::click());
                    let details_resp = details_resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text("View Details");
                    details_center_y = Some(details_rect.center().y);

                    let play_center = details_rect.center();
                    if details_resp.hovered() {
                        ui.painter().circle_stroke(
                            play_center,
                            btn_r + 2.5,
                            Stroke::new(3.0, Color32::from_rgba_unmultiplied(0xE8, 0xB0, 0x4B, 52)),
                        );
                    }
                    ui.painter().circle_filled(
                        play_center,
                        btn_r,
                        if details_resp.hovered() {
                            theme::PRIMARY_HOVER
                        } else {
                            theme::PRIMARY
                        },
                    );

                    // Centered rounded dark play triangle (shifted right 2.0px optically)
                    let icon_color = theme::PRIMARY_TEXT;
                    let tri_cx = play_center.x + 2.0;
                    let tri_cy = play_center.y;
                    let tri_verts = vec![
                        Pos2::new(tri_cx - 6.5, tri_cy - 7.5),
                        Pos2::new(tri_cx + 6.5, tri_cy),
                        Pos2::new(tri_cx - 6.5, tri_cy + 7.5),
                    ];
                    ui.painter().add(Shape::convex_polygon(
                        tri_verts.clone(),
                        icon_color,
                        Stroke::new(2.2, icon_color),
                    ));
                    for &v in &tri_verts {
                        ui.painter().circle_filled(v, 1.1, icon_color);
                    }

                    if details_resp.clicked() {
                        crate::ui::details_modal::record_details_origin_rect(ui.ctx(), active_rect);
                        action = Some(DiscoverUiAction::OpenDetails(item.clone()));
                    }

                    // Right: Add to Library / Status Circle (44x44)
                    let hero_menu_state_id = egui::Id::unique("hero_status_menu_open");
                    let hero_item_key = item.unique_key();
                    let mut open_hero_menu = ui
                        .ctx()
                        .data(|d| d.get_temp::<Option<String>>(hero_menu_state_id).unwrap_or(None));
                    let hero_menu_open = open_hero_menu.as_deref() == Some(hero_item_key.as_str());

                    let (status_rect, status_resp) =
                        ui.allocate_exact_size(vec2(btn_diam, btn_diam), Sense::click());
                    let status_tip = match saved_status {
                        Some(st) => format!("{} — Change status", st.as_str()),
                        None => "Add to Library".to_string(),
                    };
                    let status_anchor_resp = status_resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(status_tip);
                    let status_active = status_anchor_resp.hovered() || hero_menu_open;
                    let status_center = status_rect.center();

                    if let Some(status) = saved_status {
                        let dot = status.dot_color();
                        let fill = if status_active {
                            Color32::from_rgba_unmultiplied(
                                ((20u16 * 195 + dot.r() as u16 * 60) / 255) as u8,
                                ((24u16 * 195 + dot.g() as u16 * 60) / 255) as u8,
                                ((32u16 * 195 + dot.b() as u16 * 60) / 255) as u8,
                                235,
                            )
                        } else {
                            Color32::from_rgba_unmultiplied(
                                ((20u16 * 223 + dot.r() as u16 * 32) / 255) as u8,
                                ((24u16 * 223 + dot.g() as u16 * 32) / 255) as u8,
                                ((32u16 * 223 + dot.b() as u16 * 32) / 255) as u8,
                                225,
                            )
                        };
                        let ring_alpha = if status_active { 230 } else { 175 };
                        let ring_color =
                            Color32::from_rgba_unmultiplied(dot.r(), dot.g(), dot.b(), ring_alpha);
                        ui.painter().circle(
                            status_center,
                            btn_r - 0.625,
                            fill,
                            Stroke::new(1.25, ring_color),
                        );

                        // Vector checkmark (2 joined segments with rounded caps/joint)
                        let check_color = Color32::from_rgb(
                            dot.r().saturating_add(16),
                            dot.g().saturating_add(16),
                            dot.b().saturating_add(16),
                        );
                        let p0 = Pos2::new(status_center.x - 6.5, status_center.y + 0.5);
                        let p1 = Pos2::new(status_center.x - 2.0, status_center.y + 5.0);
                        let p2 = Pos2::new(status_center.x + 7.0, status_center.y - 4.5);
                        let check_stroke = Stroke::new(2.3, check_color);
                        ui.painter().line_segment([p0, p1], check_stroke);
                        ui.painter().line_segment([p1, p2], check_stroke);
                        for pt in [p0, p1, p2] {
                            ui.painter().circle_filled(pt, 1.15, check_color);
                        }
                    } else {
                        let fill = if status_active {
                            Color32::from_rgba_unmultiplied(36, 40, 48, 235)
                        } else {
                            Color32::from_rgba_unmultiplied(20, 24, 32, 220)
                        };
                        let ring_color = if status_active {
                            theme::GOLD_BORDER_SUBTLE
                        } else {
                            Color32::from_rgba_unmultiplied(255, 255, 255, 62)
                        };
                        ui.painter().circle(
                            status_center,
                            btn_r - 0.625,
                            fill,
                            Stroke::new(1.25, ring_color),
                        );

                        // Vector "+" icon (2 perpendicular segments with rounded caps)
                        let plus_color = Color32::from_rgb(0xF8, 0xFA, 0xFC);
                        let half_len = 7.5_f32;
                        let plus_stroke = Stroke::new(2.2, plus_color);
                        let h0 = Pos2::new(status_center.x - half_len, status_center.y);
                        let h1 = Pos2::new(status_center.x + half_len, status_center.y);
                        let v0 = Pos2::new(status_center.x, status_center.y - half_len);
                        let v1 = Pos2::new(status_center.x, status_center.y + half_len);
                        ui.painter().line_segment([h0, h1], plus_stroke);
                        ui.painter().line_segment([v0, v1], plus_stroke);
                        for pt in [h0, h1, v0, v1] {
                            ui.painter().circle_filled(pt, 1.1, plus_color);
                        }
                    }

                    if status_anchor_resp.clicked() {
                        open_hero_menu = if hero_menu_open {
                            None
                        } else {
                            Some(hero_item_key.clone())
                        };
                    }

                    if let Some(choice) = render_status_picker_popup(
                        ui.ctx(),
                        "hero_status_popup",
                        status_anchor_resp.rect,
                        &mut open_hero_menu,
                        &hero_item_key,
                        saved_status,
                    ) {
                        action = Some(match choice {
                            StatusPickerChoice::SetStatus(chosen_status) => {
                                DiscoverUiAction::SetStatus(item.clone(), chosen_status)
                            }
                            StatusPickerChoice::SetWatchPriority(p) => {
                                DiscoverUiAction::SetWatchPriority(item.clone(), p)
                            }
                            StatusPickerChoice::RemoveFromLibrary => {
                                DiscoverUiAction::RemoveFromLibrary(item.clone())
                            }
                        });
                    }
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(hero_menu_state_id, open_hero_menu));
                },
            )
            .response;
        action_row_center_y = details_center_y.or(Some(action_row_resp.rect.center().y));

        content_ui.add_space(18.0);
        render_hero_text_overlay(&mut content_ui, item, hero_idx);
    }

    // Bottom-Right Carousel Indicators & Arrows inside active_rect (26.0px right/bottom inset)
    if hero_count > 1 {
        let baseline_y = action_row_center_y.unwrap_or(active_rect.bottom() - 45.0);
        let nav_right = active_rect.right() - 26.0;
        let nav_left = (active_rect.left() + 26.0 + content_w + 16.0)
            .min(nav_right - 160.0)
            .max(active_rect.left() + 26.0);
        let nav_rect = Rect::from_min_max(
            Pos2::new(nav_left, baseline_y - 17.0),
            Pos2::new(nav_right, baseline_y + 17.0),
        );
        let mut nav_ui = ui.new_child(
            egui::UiBuilder::new()
                .scope_id(ui.make_persistent_id("hero_deck_nav"))
                .max_rect(nav_rect)
                .layout(Layout::right_to_left(Align::Center)),
        );
        if fg_ui_opacity < 1.0 {
            nav_ui.set_clip_rect(row_rect);
            nav_ui.multiply_opacity(fg_ui_opacity);
        }
        nav_ui.spacing_mut().item_spacing = vec2(8.0, 0.0);

        let next_btn = egui::Button::new(
            RichText::new("›").size(18.0).strong().color(Color32::WHITE),
        )
        .fill(theme::HERO_SECONDARY_FILL)
        .stroke(Stroke::new(1.0, theme::FROST_GLASS_STROKE))
        .corner_radius(CornerRadius::same(17))
        .min_size(vec2(34.0, 34.0));
        if nav_ui
            .add(next_btn)
            .on_hover_cursor(CursorIcon::PointingHand)
            .clicked()
        {
            *hero_index_mut = (hero_idx + 1) % hero_count;
        }

        let prev_btn = egui::Button::new(
            RichText::new("‹").size(18.0).strong().color(Color32::WHITE),
        )
        .fill(theme::HERO_SECONDARY_FILL)
        .stroke(Stroke::new(1.0, theme::FROST_GLASS_STROKE))
        .corner_radius(CornerRadius::same(17))
        .min_size(vec2(34.0, 34.0));
        if nav_ui
            .add(prev_btn)
            .on_hover_cursor(CursorIcon::PointingHand)
            .clicked()
        {
            *hero_index_mut = (hero_idx + hero_count - 1) % hero_count;
        }

        nav_ui.add_space(6.0);
        for idx in (0..hero_count).rev() {
            let is_active = idx == hero_idx;
            let pill_size = if is_active {
                vec2(18.0, 5.0)
            } else {
                vec2(6.0, 5.0)
            };
            let (pill_rect, pill_resp) = nav_ui.allocate_exact_size(pill_size, Sense::click());
            let pill_color = if is_active {
                Color32::from_rgba_unmultiplied(255, 255, 255, 235)
            } else if pill_resp.hovered() {
                Color32::from_rgba_unmultiplied(255, 255, 255, 160)
            } else {
                Color32::from_rgba_unmultiplied(255, 255, 255, 72)
            };
            nav_ui
                .painter()
                .rect_filled(pill_rect, CornerRadius::same(3), pill_color);
            if pill_resp
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                *hero_index_mut = idx;
            }
        }
    }

    // Layer 3 (Highest Z-Order): Outgoing top banner sliding left/right & fading out
    if let Some((anim, eased)) = active_anim {
        let dir = if anim.forward { -1.0 } else { 1.0 };
        let slide_x = dir * eased * (active_rect.width() * 0.38);
        let out_scale = 1.0 - 0.04 * eased;
        let outgoing_rect = Rect::from_center_size(
            active_rect.center() + vec2(slide_x, 0.0),
            active_rect.size() * out_scale,
        );
        let out_alpha = 1.0 - eased;
        if out_alpha > 0.01 {
            // Paint opaque dark card backing before outgoing translucent layer so background cards/icons never bleed through
            ui.painter().with_clip_rect(row_rect).rect_filled(
                outgoing_rect,
                CornerRadius::same(16),
                Color32::from_rgba_unmultiplied(8, 10, 15, (out_alpha * 255.0).round() as u8),
            );
            let mut out_ui = ui.new_child(egui::UiBuilder::new().max_rect(row_rect));
            out_ui.set_clip_rect(row_rect);
            out_ui.multiply_opacity(out_alpha);
            let out_item = hero_items[anim.from_idx];
            let out_content_w = (outgoing_rect.width() * 0.54).clamp(270.0, 440.0);
            paint_hero_banner_surface(
                &mut out_ui,
                &ctx,
                outgoing_rect,
                CornerRadius::same(16),
                out_item,
                out_content_w,
                (200.0 * out_alpha).round() as u8,
                resolved_hero_backdrops,
                image_cache,
                runtime,
                tx,
            );
            let out_content_rect = Rect::from_min_max(
                Pos2::new(outgoing_rect.left() + 26.0, outgoing_rect.top() + 26.0),
                Pos2::new(
                    (outgoing_rect.left() + 26.0 + out_content_w).min(outgoing_rect.right() - 26.0),
                    outgoing_rect.bottom() - 26.0,
                ),
            );
            if out_content_rect.width() > 160.0 && out_content_rect.height() > 90.0 {
                let mut out_text_ui = out_ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(out_content_rect)
                        .layout(Layout::bottom_up(Align::LEFT)),
                );
                out_text_ui.set_clip_rect(row_rect);
                out_text_ui.multiply_opacity(out_alpha);
                out_text_ui.spacing_mut().item_spacing = vec2(6.0, 0.0);
                out_text_ui.add_space(56.0);
                render_hero_text_overlay(&mut out_text_ui, out_item, anim.from_idx);
            }
        }
    }

    // Start new 300ms transition whenever hero_index changed via Card +1/+2, ›, ‹, or dots
    let new_idx = *hero_index_mut;
    if !is_snapshot && new_idx != prev_idx && hero_count > 1 {
        let from_source_rect = if hero_count >= 2 && new_idx == (prev_idx + 1) % hero_count {
            card1_rect
        } else if hero_count >= 3 && new_idx == (prev_idx + 2) % hero_count {
            card2_rect
        } else {
            None
        };
        let forward = !(hero_count > 2 && new_idx == (prev_idx + hero_count - 1) % hero_count);
        ctx.data_mut(|d| {
            d.insert_temp(
                anim_id,
                HeroDeckAnimState {
                    from_idx: prev_idx,
                    to_idx: new_idx,
                    from_source_rect,
                    forward,
                    started_at: now,
                },
            );
        });
        ctx.request_repaint();
    }

    // 5-second automatic slideshow advancement (pauses on hover, open status menu, or active animation)
    if !is_snapshot && hero_count > 1 {
        let current_idx = *hero_index_mut;
        let autoplay_id = egui::Id::unique("discover_hero_autoplay_state");
        let mut autoplay = ctx
            .data(|d| d.get_temp::<HeroAutoplayState>(autoplay_id))
            .filter(|state| state.last_count == hero_count && state.last_idx == current_idx)
            .unwrap_or(HeroAutoplayState {
                last_idx: current_idx,
                last_count: hero_count,
                last_advance_at: now,
            });

        let is_hovered = ui.rect_contains_pointer(row_rect);
        let is_menu_open = ctx
            .data(|d| {
                d.get_temp::<Option<String>>(egui::Id::unique("hero_status_menu_open"))
                    .unwrap_or(None)
            })
            .is_some();
        let is_animating = ctx
            .data(|d| d.get_temp::<HeroDeckAnimState>(anim_id))
            .is_some();

        if is_hovered || is_menu_open || is_animating {
            autoplay.last_advance_at = now;
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(250));
        } else {
            let elapsed = now.saturating_duration_since(autoplay.last_advance_at);
            let interval = std::time::Duration::from_secs(5);
            if elapsed >= interval {
                let next_idx = (current_idx + 1) % hero_count;
                *hero_index_mut = next_idx;
                ctx.data_mut(|d| {
                    d.insert_temp(
                        anim_id,
                        HeroDeckAnimState {
                            from_idx: current_idx,
                            to_idx: next_idx,
                            from_source_rect: card1_rect,
                            forward: true,
                            started_at: now,
                        },
                    );
                });
                autoplay.last_idx = next_idx;
                autoplay.last_advance_at = now;
                ui.ctx().request_repaint();
            } else {
                ui.ctx().request_repaint_after(interval - elapsed);
            }
        }

        ctx.data_mut(|d| d.insert_temp(autoplay_id, autoplay));
    }

    action
}

fn show_hidden_hscroll_shelf<R>(
    ui: &mut egui::Ui,
    scroll: ScrollArea,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::scroll_area::ScrollAreaOutput<R> {
    ui.scope(|ui| {
        let s = &mut ui.style_mut().spacing.scroll;
        s.floating = true;
        s.bar_width = 0.0;
        s.floating_width = 0.0;
        s.floating_allocated_width = 0.0;
        s.dormant_background_opacity = 0.0;
        s.active_background_opacity = 0.0;
        s.interact_background_opacity = 0.0;
        s.dormant_handle_opacity = 0.0;
        s.active_handle_opacity = 0.0;
        s.interact_handle_opacity = 0.0;

        scroll
            .vscroll(false)
            .scroll_bar_visibility(
                egui::containers::scroll_area::ScrollBarVisibility::AlwaysHidden,
            )
            .show(ui, add_contents)
    })
    .inner
}

fn render_continue_watching_row(
    ui: &mut egui::Ui,
    entries: &[&LibraryEntry],
    image_cache: &mut ImageCache,
    runtime: &tokio::runtime::Runtime,
    tx: &mpsc::Sender<AppEvent>,
) -> Option<DiscoverUiAction> {
    let mut action: Option<DiscoverUiAction> = None;

    ui.label(
        RichText::new("Continue Watching")
            .size(17.0)
            .strong()
            .color(theme::TEXT_PRIMARY),
    );
    ui.add_space(12.0);

    show_hidden_hscroll_shelf(
        ui,
        ScrollArea::horizontal().id_salt("continue_watching_scroll"),
        |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = vec2(14.0, 0.0);

                for &entry in entries {
                    let card_w = 272.0;
                    let card_h = 84.0;
                    let (card_rect, card_resp) =
                        ui.allocate_exact_size(vec2(card_w, card_h), Sense::click());

                    let is_hovered = card_resp.hovered() || ui.rect_contains_pointer(card_rect);
                    let card_fill = if is_hovered {
                        theme::BG_CW_CARD_HOVER
                    } else {
                        theme::BG_CW_CARD
                    };
                    let card_border = if is_hovered {
                        theme::BORDER_HOVER
                    } else {
                        theme::BORDER_CW_CARD
                    };

                    ui.painter().rect(
                        card_rect,
                        CornerRadius::same(12),
                        card_fill,
                        Stroke::new(1.0, card_border),
                        StrokeKind::Inside,
                    );

                    // Left Thumbnail (44x66 2:3 portrait, radius 7) inside 10px left padding
                    let thumb_size = vec2(44.0, 66.0);
                    let thumb_rect = Rect::from_min_size(
                        Pos2::new(
                            card_rect.left() + 10.0,
                            card_rect.center().y - thumb_size.y * 0.5,
                        ),
                        thumb_size,
                    );
                    let art_path = if !entry.poster_path.trim().is_empty() {
                        entry.poster_path.as_str()
                    } else {
                        entry.backdrop_path.as_str()
                    };
                    let thumb_tid = image_cache
                        .get_or_request(ui.ctx(), "w342", art_path, runtime, tx)
                        .or_else(|| image_cache.get_cached("w185", art_path));
                    if let Some(tid) = thumb_tid {
                        let uv = crate::ui::details_modal::cover_uv_rect(
                            ui.ctx(),
                            tid,
                            thumb_rect,
                        );
                        egui::Image::new((tid, thumb_rect.size()))
                            .uv(uv)
                            .corner_radius(CornerRadius::same(7))
                            .paint_at(ui, thumb_rect);
                    } else {
                        ui.painter().rect_filled(
                            thumb_rect,
                            CornerRadius::same(7),
                            Color32::from_rgb(0x21, 0x28, 0x36),
                        );
                    }
                    ui.painter().rect_stroke(
                        thumb_rect,
                        CornerRadius::same(7),
                        Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 20)),
                        StrokeKind::Inside,
                    );

                    // Right Circular Action Button (40x40 circle): +1 Ep for episodic, ✓ Completed for Movies
                    let mut action_btn_clicked = false;
                    let action_btn_hovered;
                    let right_reserve = 60.0;
                    let btn_rect = Rect::from_min_size(
                        Pos2::new(card_rect.right() - 52.0, card_rect.center().y - 20.0),
                        vec2(40.0, 40.0),
                    );
                    let mut btn_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(btn_rect)
                            .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
                    );
                    if entry.is_episodic() {
                        let at_cap = entry.total_episodes > 0
                            && entry.current_episode >= entry.total_episodes;
                        let btn_resp = btn_ui.allocate_rect(btn_rect, Sense::click());
                        action_btn_hovered = btn_resp.hovered();
                        let circle_fill = if at_cap {
                            Color32::from_rgb(0x1E, 0x24, 0x30)
                        } else if action_btn_hovered {
                            Color32::from_rgb(0x35, 0x3F, 0x54)
                        } else {
                            Color32::from_rgb(0x26, 0x2D, 0x3B)
                        };
                        let circle_stroke = if !at_cap && action_btn_hovered {
                            theme::GOLD_BORDER_SUBTLE
                        } else {
                            Color32::from_rgb(0x38, 0x42, 0x54)
                        };
                        btn_ui.painter().circle(
                            btn_rect.center(),
                            20.0,
                            circle_fill,
                            Stroke::new(1.0, circle_stroke),
                        );
                        btn_ui.painter().text(
                            btn_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            "+1 Ep",
                            egui::FontId::new(11.0, egui::FontFamily::Proportional),
                            if at_cap {
                                theme::TEXT_MUTED
                            } else {
                                Color32::from_rgb(0xE2, 0xE8, 0xF0)
                            },
                        );

                        if !at_cap && action_btn_hovered {
                            btn_ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        if !at_cap && btn_resp.clicked() {
                            action_btn_clicked = true;
                            action = Some(DiscoverUiAction::IncrementEpisode {
                                imdb_id: entry.imdb_id.clone(),
                                tmdb_id: entry.tmdb_id,
                                media_type: entry.media_type.clone(),
                            });
                        }
                    } else {
                        let btn_resp = btn_ui
                            .allocate_rect(btn_rect, Sense::click())
                            .on_hover_text("Mark as Completed");
                        action_btn_hovered = btn_resp.hovered();
                        let completed_accent = WatchStatus::Completed.dot_color();
                        let (circle_fill, circle_stroke, icon_color) = if action_btn_hovered {
                            (
                                Color32::from_rgb(0x16, 0x2E, 0x3F),
                                completed_accent,
                                completed_accent,
                            )
                        } else {
                            (
                                Color32::from_rgb(0x26, 0x2D, 0x3B),
                                Color32::from_rgb(0x38, 0x42, 0x54),
                                Color32::from_rgb(0xE2, 0xE8, 0xF0),
                            )
                        };
                        btn_ui.painter().circle(
                            btn_rect.center(),
                            20.0,
                            circle_fill,
                            Stroke::new(1.0, circle_stroke),
                        );
                        let c = btn_rect.center();
                        let check_stroke = Stroke::new(2.0, icon_color);
                        btn_ui.painter().line_segment(
                            [Pos2::new(c.x - 6.0, c.y + 0.5), Pos2::new(c.x - 1.5, c.y + 5.0)],
                            check_stroke,
                        );
                        btn_ui.painter().line_segment(
                            [Pos2::new(c.x - 1.5, c.y + 5.0), Pos2::new(c.x + 6.5, c.y - 4.5)],
                            check_stroke,
                        );
                        if action_btn_hovered {
                            btn_ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        if btn_resp.clicked() {
                            action_btn_clicked = true;
                            action = Some(DiscoverUiAction::SetStatus(
                                entry.to_media_item(),
                                WatchStatus::Completed,
                            ));
                        }
                    }

                    // Middle Column
                    let info_rect = Rect::from_min_max(
                        Pos2::new(thumb_rect.right() + 12.0, card_rect.top() + 10.0),
                        Pos2::new(card_rect.right() - right_reserve, card_rect.bottom() - 10.0),
                    );
                    let mut info_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(info_rect)
                            .layout(Layout::left_to_right(Align::Center)),
                    );
                    info_ui.set_clip_rect(info_rect.intersect(ui.clip_rect()));

                    let frac_opt = if entry.is_episodic() && entry.total_episodes > 0 {
                        Some(
                            (entry.current_episode as f32 / entry.total_episodes as f32)
                                .clamp(0.0, 1.0),
                        )
                    } else if entry.is_episodic() && entry.current_episode > 0 {
                        Some(0.35)
                    } else if entry.is_episodic() {
                        Some(0.0)
                    } else {
                        None
                    };

                    info_ui.vertical(|info_ui| {
                        info_ui.set_width(info_rect.width());
                        info_ui.set_max_width(info_rect.width());
                        info_ui.spacing_mut().item_spacing = vec2(4.0, 2.0);

                        info_ui.add(
                            egui::Label::new(
                                RichText::new(&entry.title)
                                    .size(13.5)
                                    .strong()
                                    .color(theme::TEXT_PRIMARY),
                            )
                            .truncate()
                            .selectable(false),
                        );

                        // Subtitle row (+ percentage right-aligned above progress bar edge)
                        let (sub_row_rect, _) = info_ui.allocate_exact_size(
                            vec2(info_rect.width(), 16.0),
                            Sense::hover(),
                        );
                        let sub_text = if entry.is_episodic() {
                            format!(
                                "S{} • Ep {}",
                                entry.current_season.max(1),
                                entry.current_episode
                            )
                        } else {
                            entry.badge_category().label().to_string()
                        };
                        info_ui.painter().text(
                            Pos2::new(sub_row_rect.left(), sub_row_rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            sub_text,
                            egui::FontId::new(11.5, egui::FontFamily::Proportional),
                            theme::TEXT_MUTED,
                        );
                        if entry.paused_at_seconds <= 0
                            && entry.is_episodic()
                            && entry.total_episodes > 0
                            && let Some(frac) = frac_opt
                        {
                            info_ui.painter().text(
                                Pos2::new(sub_row_rect.right(), sub_row_rect.center().y),
                                egui::Align2::RIGHT_CENTER,
                                format!("{:.0}%", frac * 100.0),
                                egui::FontId::new(11.0, egui::FontFamily::Proportional),
                                theme::TEXT_MUTED,
                            );
                        }

                        info_ui.add_space(3.0);

                        // Bottom Progress Indicator
                        if entry.paused_at_seconds > 0 {
                            let paused_text =
                                format!("⏱ Paused {}", format_timestamp(entry.paused_at_seconds));
                            egui::Frame::new()
                                .fill(theme::PAUSED_BG)
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Margin::symmetric(8, 2))
                                .show(info_ui, |ui| {
                                    ui.label(
                                        RichText::new(paused_text)
                                            .size(11.0)
                                            .color(theme::PAUSED_BLUE),
                                    );
                                });
                        } else if let Some(frac) = frac_opt {
                            let bar_w = info_rect.width().max(48.0);
                            let (bar_rect, _) =
                                info_ui.allocate_exact_size(vec2(bar_w, 4.0), Sense::hover());
                            info_ui.painter().rect_filled(
                                bar_rect,
                                CornerRadius::same(2),
                                Color32::from_rgb(0x2B, 0x34, 0x45),
                            );
                            let fill_w =
                                (bar_rect.width() * frac).max(if frac > 0.0 { 4.0 } else { 0.0 });
                            if fill_w > 0.0 {
                                info_ui.painter().rect_filled(
                                    Rect::from_min_size(bar_rect.min, vec2(fill_w, 4.0)),
                                    CornerRadius::same(2),
                                    theme::INDIGO_PROGRESS,
                                );
                            }
                        } else {
                            info_ui.label(
                                RichText::new("Watching")
                                    .size(11.0)
                                    .color(theme::TEXT_MUTED),
                            );
                        }
                    });

                    if card_resp.hovered() && !action_btn_clicked && !action_btn_hovered {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                    if card_resp.clicked() && !action_btn_clicked && !action_btn_hovered {
                        crate::ui::details_modal::record_details_origin_rect(
                            ui.ctx(),
                            card_resp.rect,
                        );
                        action = Some(DiscoverUiAction::OpenDetails(entry.to_media_item()));
                    }
                }
            });
        });

    action
}

fn split_recommendation_heading(heading: &str) -> (Option<&'static str>, &str) {
    if let Some(rest) = heading.trim().strip_prefix("Because You're Watching ") {
        let rest_trimmed = rest.trim();
        if !rest_trimmed.is_empty() {
            return (Some("Because You're Watching"), rest_trimmed);
        }
    }
    (None, heading)
}

fn render_recommendation_shelf_row(
    ui: &mut egui::Ui,
    shelf: &RecommendationShelf,
    visible_items: &[&MediaItem],
    hovered_card_id: &mut Option<String>,
    library_statuses: &LibraryStatusIndex,
    image_cache: &mut ImageCache,
    runtime: &tokio::runtime::Runtime,
    tx: &mpsc::Sender<AppEvent>,
) -> Option<DiscoverUiAction> {
    let mut action: Option<DiscoverUiAction> = None;

    let row_w = ui.available_width();
    ui.allocate_ui_with_layout(
        vec2(row_w, 0.0),
        Layout::left_to_right(Align::Max),
        |ui| {
            match split_recommendation_heading(&shelf.heading) {
                (Some(eyebrow), titles_text) => {
                    let title_max_w = (row_w - 180.0).clamp(240.0, 460.0);
                    ui.allocate_ui_with_layout(
                        vec2(title_max_w, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.label(
                                RichText::new(eyebrow)
                                    .size(13.0)
                                    .color(theme::TEXT_MUTED),
                            );
                            let mut job = egui::text::LayoutJob::default();
                            job.wrap.max_width = title_max_w;
                            job.append(
                                titles_text,
                                0.0,
                                egui::text::TextFormat {
                                    font_id: egui::FontId::new(
                                        26.0,
                                        egui::FontFamily::Proportional,
                                    ),
                                    color: theme::TEXT_PRIMARY,
                                    line_height: Some(30.0),
                                    ..Default::default()
                                },
                            );
                            ui.add(egui::Label::new(job).wrap());
                        },
                    );
                }
                (None, fallback_heading) => {
                    ui.label(
                        RichText::new(fallback_heading)
                            .size(17.0)
                            .strong()
                            .color(theme::TEXT_PRIMARY),
                    );
                }
            }

            ui.with_layout(Layout::right_to_left(Align::Max), |ui| {
                let see_all_label = match shelf.genre {
                    Some(genre) => format!("See all {} →", genre.label()),
                    None => format!("See all {} →", shelf.category.label()),
                };
                let see_all_btn = egui::Button::new(
                    RichText::new(see_all_label)
                        .size(12.5)
                        .strong()
                        .color(theme::PRIMARY),
                )
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::NONE)
                .corner_radius(CornerRadius::same(10));
                if ui
                    .add(see_all_btn)
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    action = Some(match shelf.genre {
                        Some(genre) => DiscoverUiAction::BrowseGenre(genre),
                        None => DiscoverUiAction::BrowseCategory(shelf.category),
                    });
                }
            });
        },
    );

    ui.add_space(12.0);

    let (_, card_w, _) = discover_grid_layout(ui.available_width());
    let strip_salt = format!("rec_strip_{}", shelf.shelf_key);
    let pending_id = ui.make_persistent_id(format!("rec_strip_pending_{}", shelf.shelf_key));
    let pending_x = ui.ctx().data_mut(|d| {
        let val = d.get_temp::<f32>(pending_id);
        if val.is_some() {
            d.remove::<f32>(pending_id);
        }
        val
    });
    let mut scroll = ScrollArea::horizontal().id_salt(&strip_salt);
    if let Some(target_x) = pending_x {
        scroll = scroll.horizontal_scroll_offset(target_x);
    }
    let strip_out = show_hidden_hscroll_shelf(ui, scroll, |ui| {
            let mut deferred_cards: Vec<DeferredDiscoverCard<'_>> = Vec::new();
            ui.add_space(12.0);
            ui.horizontal_top(|ui| {
                ui.add_space(6.0);
                ui.spacing_mut().item_spacing = vec2(TRENDING_SPACING, 0.0);
                for &item in visible_items {
                    let saved_status = library_statuses.get_for_item(item);
                    let saved_priority = library_statuses.get_priority_for_item(item);
                    let card_salt = format!("rec_{}_{}", shelf.shelf_key, item.unique_key());
                    let (card_act, deferred) = layout_discover_poster_card(
                        ui,
                        &card_salt,
                        card_w,
                        item,
                        saved_status,
                        saved_priority,
                        hovered_card_id,
                        image_cache,
                        runtime,
                        tx,
                    );
                    if let Some(act) = card_act {
                        map_card_action(item, act, &mut action);
                    }
                    if let Some(d) = deferred {
                        deferred_cards.push(d);
                    }
                }
                ui.add_space(6.0);
            });
            deferred_cards.sort_by(|a, b| a.hover_t.total_cmp(&b.hover_t));
            for d in deferred_cards {
                paint_discover_poster_card_visual(
                    ui,
                    &d.id_salt,
                    d.base_rect,
                    d.item,
                    d.hover_t,
                    d.this_active,
                    image_cache,
                    runtime,
                    tx,
                );
            }
            ui.add_space(12.0);
        });

    let viewport_rect = strip_out.inner_rect;
    let max_scroll = (strip_out.content_size.x - viewport_rect.width()).max(0.0);
    if max_scroll > 2.0 {
        let cur_x = strip_out.state.clamped_offset().x;
        let step_px = (card_w + TRENDING_SPACING) * 3.0;
        let poster_mid_y = viewport_rect.top() + 12.0 + (card_w * 1.5) * 0.5;
        let btn_size = 32.0_f32;
        let mut next_offset: Option<f32> = None;

        if cur_x > 2.0 {
            let left_rect = Rect::from_center_size(
                Pos2::new(
                    viewport_rect.left() + 18.0,
                    poster_mid_y.min(viewport_rect.center().y),
                ),
                vec2(btn_size, btn_size),
            );
            let mut left_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(left_rect)
                    .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
            );
            let left_btn = egui::Button::new(
                RichText::new("‹").size(17.0).strong().color(Color32::WHITE),
            )
            .fill(Color32::from_rgba_unmultiplied(22, 27, 36, 215))
            .stroke(Stroke::new(1.0, theme::FROST_GLASS_STROKE))
            .corner_radius(CornerRadius::same(16))
            .min_size(vec2(btn_size, btn_size));
            if left_ui
                .add(left_btn)
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                next_offset = Some((cur_x - step_px).max(0.0));
            }
        }

        if cur_x < max_scroll - 2.0 {
            let right_rect = Rect::from_center_size(
                Pos2::new(
                    viewport_rect.right() - 18.0,
                    poster_mid_y.min(viewport_rect.center().y),
                ),
                vec2(btn_size, btn_size),
            );
            let mut right_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(right_rect)
                    .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
            );
            let right_btn = egui::Button::new(
                RichText::new("›").size(17.0).strong().color(Color32::WHITE),
            )
            .fill(Color32::from_rgba_unmultiplied(22, 27, 36, 215))
            .stroke(Stroke::new(1.0, theme::FROST_GLASS_STROKE))
            .corner_radius(CornerRadius::same(16))
            .min_size(vec2(btn_size, btn_size));
            if right_ui
                .add(right_btn)
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                next_offset = Some((cur_x + step_px).min(max_scroll));
            }
        }

        if let Some(target_x) = next_offset {
            ui.ctx().data_mut(|d| d.insert_temp(pending_id, target_x));
            ui.ctx().request_repaint();
        }
    }

    action
}

fn render_error_banner(
    ui: &mut egui::Ui,
    err: &str,
    action: &mut Option<DiscoverUiAction>,
) {
    egui::Frame::new()
        .fill(Color32::from_rgb(0x2D, 0x16, 0x1B))
        .stroke(Stroke::new(1.0, Color32::from_rgb(0x99, 0x1B, 0x1B)))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(
                egui::Label::new(RichText::new(err).size(13.0).color(theme::TEXT_DANGER)).wrap(),
            );
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if ui.button("Retry").clicked() {
                    *action = Some(DiscoverUiAction::Refresh);
                }
                if ui.button("Open Settings").clicked() {
                    *action = Some(DiscoverUiAction::OpenSettings);
                }
                if ui.button("Open My Library").clicked() {
                    *action = Some(DiscoverUiAction::SwitchToLibrary);
                }
            });
        });
}

fn render_empty_state(
    ui: &mut egui::Ui,
    page: u32,
    total_pages: u32,
    action: &mut Option<DiscoverUiAction>,
) {
    ui.add_space(24.0);
    ui.vertical_centered(|ui| {
        egui::Frame::new()
            .fill(theme::BG_ELEVATED)
            .stroke(Stroke::new(1.0, theme::BORDER_CARD))
            .corner_radius(CornerRadius::same(14))
            .inner_margin(Margin::same(24))
            .show(ui, |ui| {
                ui.set_max_width(ui.available_width().min(480.0));
                ui.label(
                    RichText::new("No matching titles found")
                        .size(16.0)
                        .strong()
                        .color(theme::TEXT_PRIMARY),
                );
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "Try switching categories (All / Movies / Web Series / Anime) or refining your search query.",
                        )
                        .size(13.0)
                        .color(theme::TEXT_MUTED),
                    )
                    .wrap(),
                );
                if page < total_pages {
                    ui.add_space(12.0);
                    let btn = egui::Button::new(
                        RichText::new("Load More Titles")
                            .size(13.5)
                            .strong()
                            .color(theme::PRIMARY_TEXT),
                    )
                    .fill(theme::PRIMARY)
                    .corner_radius(CornerRadius::same(10))
                    .min_size(vec2(170.0, 34.0));
                    if ui.add(btn).clicked() {
                        *action = Some(DiscoverUiAction::LoadMore);
                    }
                }
            });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Pos2, RawInput, Rect, Shape};

    fn collect_texts(shapes: &[egui::epaint::ClippedShape]) -> Vec<String> {
        fn walk(shape: &Shape, out: &mut Vec<String>) {
            match shape {
                Shape::Vec(children) => {
                    for ch in children {
                        walk(ch, out);
                    }
                }
                Shape::Text(ts) if !ts.galley.text().is_empty() => {
                    out.push(ts.galley.text().to_string());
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

    fn sample_item(imdb_id: &str, media_type: &str, is_anime: bool, title: &str) -> MediaItem {
        MediaItem {
            imdb_id: imdb_id.to_string(),
            tmdb_id: 0,
            media_type: media_type.to_string(),
            is_anime,
            title: title.to_string(),
            original_title: title.to_string(),
            tagline: String::new(),
            overview: "A gripping cinematic story.".to_string(),
            release_year: "2024".to_string(),
            poster_path: String::new(),
            backdrop_path: String::new(),
            imdb_rating: 8.5,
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
        }
    }

    #[test]
    fn discover_hides_completed_renders_borderless_hero_continue_watching_and_clean_header() {
        let items = vec![
            sample_item("tt1000001", "movie", false, "Completed Movie"),
            sample_item("tt1000002", "tv", false, "Completed Series"),
            sample_item("tt1000003", "tv", true, "Completed Anime"),
            sample_item("tt1000004", "movie", false, "Dune: Part Two"),
            sample_item("tt1000005", "tv", false, "Unwatched Series"),
            sample_item("tt1000006", "tv", true, "Plan Anime"),
        ];

        let mut cw_ep = sample_item("tt1000007", "tv", false, "Arcane")
            .to_library_entry(WatchStatus::Watching);
        cw_ep.current_season = 2;
        cw_ep.current_episode = 4;
        cw_ep.total_episodes = 9;

        let mut cw_paused = sample_item("tt1000008", "movie", false, "Inception")
            .to_library_entry(WatchStatus::Watching);
        cw_paused.paused_at_seconds = 872; // 14:32

        let watching_entries = vec![cw_ep, cw_paused];

        let mut statuses = LibraryStatusIndex::default();
        statuses
            .by_imdb
            .insert("tt1000001".to_string(), WatchStatus::Completed);
        statuses
            .by_imdb
            .insert("tt1000002".to_string(), WatchStatus::Completed);
        statuses
            .by_imdb
            .insert("tt1000003".to_string(), WatchStatus::Completed);
        statuses
            .by_imdb
            .insert("tt1000004".to_string(), WatchStatus::Watching);
        statuses
            .by_imdb
            .insert("tt1000006".to_string(), WatchStatus::WatchLater);

        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let cache_dir = std::env::temp_dir().join(format!(
            "cinevault_discover_ui_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&cache_dir);
        let mut cache = ImageCache::new(cache_dir.clone()).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();
        let mut hero_index = 0usize;
        let mut hovered_card_id: Option<String> = None;

        // 1. Browse mode: Borderless Hero + Continue Watching + clean Trending header (no Refresh button)
        let mut out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 1200.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(theme::BG_WINDOW))
                    .show(ui, |ui| {
                        render_discover_view(
                            ui,
                            DiscoverViewState {
                                category: MediaCategory::All,
                                selected_genre: MediaGenre::All,
                                active_query: "",
                                items: &items,
                                watching_entries: &watching_entries,
                                recommendation_shelves: &[],
                                hero_index: &mut hero_index,
                                hovered_card_id: &mut hovered_card_id,
                                page: 1,
                                total_pages: 2,
                                is_loading: false,
                                is_loading_more: false,
                                error_message: None,
                                library_statuses: &statuses,
                                resolved_hero_backdrops: &HashMap::new(),
                            },
                            &mut cache,
                            &rt,
                            &tx,
                        );
                    });
            },
        );
        let rendered_texts = collect_texts(&out.shapes);
        out.textures_delta.clear();

        // Completed items hidden from both Hero and grid
        assert!(!rendered_texts.iter().any(|t| t == "Completed Movie"));
        assert!(!rendered_texts.iter().any(|t| t == "Completed Series"));
        assert!(!rendered_texts.iter().any(|t| t == "Completed Anime"));
        // Hero Banner shows first non-completed item ("Dune: Part Two") with icon-only circular action buttons
        assert!(rendered_texts.iter().any(|t| t == "Dune: Part Two"));
        assert!(rendered_texts.iter().any(|t| t.contains("#1 TRENDING")));
        assert!(!rendered_texts.iter().any(|t| t == "▶  View Details"));
        assert!(!rendered_texts.iter().any(|t| t == "+ Add to Library"));
        assert!(!rendered_texts.iter().any(|t| t == "Watching"));
        // No Refresh button on Trending This Week header
        assert!(!rendered_texts.iter().any(|t| t.contains("Refresh")));
        // Poster-only Discover grid cards do not leak footer text at rest
        assert!(!rendered_texts.iter().any(|t| t == "Unwatched Series"));
        assert!(!rendered_texts.iter().any(|t| t == "Plan Anime"));
        // Continue Watching shelf renders episodic progress, Paused pill, and +1 Ep
        assert!(rendered_texts.iter().any(|t| t == "Continue Watching"));
        assert!(rendered_texts.iter().any(|t| t == "Arcane"));
        assert!(rendered_texts.iter().any(|t| t == "S2 • Ep 4"));
        assert!(rendered_texts.iter().any(|t| t == "44%"));
        assert!(rendered_texts.iter().any(|t| t == "+1 Ep"));
        assert!(rendered_texts.iter().any(|t| t == "Inception"));
        assert!(rendered_texts.iter().any(|t| t == "⏱ Paused 14:32"));

        // 2. Active search mode collapses Hero Banner and hides Continue Watching
        let mut search_out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 900.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(theme::BG_WINDOW))
                    .show(ui, |ui| {
                        render_discover_view(
                            ui,
                            DiscoverViewState {
                                category: MediaCategory::All,
                                selected_genre: MediaGenre::All,
                                active_query: "Dune",
                                items: &items,
                                watching_entries: &watching_entries,
                                recommendation_shelves: &[],
                                hero_index: &mut hero_index,
                                hovered_card_id: &mut hovered_card_id,
                                page: 1,
                                total_pages: 1,
                                is_loading: false,
                                is_loading_more: false,
                                error_message: None,
                                library_statuses: &statuses,
                                resolved_hero_backdrops: &HashMap::new(),
                            },
                            &mut cache,
                            &rt,
                            &tx,
                        );
                    });
            },
        );
        let search_texts = collect_texts(&search_out.shapes);
        search_out.textures_delta.clear();
        assert!(!search_texts.iter().any(|t| t == "▶  View Details"));
        assert!(!search_texts.iter().any(|t| t == "Continue Watching"));
        assert!(search_texts.iter().any(|t| t.contains("Search: \"Dune\"")));

        // 3. Empty watching_entries hides Continue Watching shelf
        let mut empty_cw_out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 1200.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(theme::BG_WINDOW))
                    .show(ui, |ui| {
                        render_discover_view(
                            ui,
                            DiscoverViewState {
                                category: MediaCategory::Movies,
                                selected_genre: MediaGenre::SciFi,
                                active_query: "",
                                items: &items,
                                watching_entries: &[],
                                recommendation_shelves: &[],
                                hero_index: &mut hero_index,
                                hovered_card_id: &mut hovered_card_id,
                                page: 1,
                                total_pages: 1,
                                is_loading: false,
                                is_loading_more: false,
                                error_message: None,
                                library_statuses: &statuses,
                                resolved_hero_backdrops: &HashMap::new(),
                            },
                            &mut cache,
                            &rt,
                            &tx,
                        );
                    });
            },
        );
        let cw_texts = collect_texts(&empty_cw_out.shapes);
        empty_cw_out.textures_delta.clear();
        assert!(!cw_texts.iter().any(|t| t == "Continue Watching"));
        assert!(cw_texts.iter().any(|t| t == "Trending Movies · Sci-Fi"));

        let _ = std::fs::remove_dir_all(&cache_dir);
    }

    #[test]
    fn hero_add_to_library_opens_status_picker_and_emits_chosen_status() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let cache_dir = std::env::temp_dir().join(format!(
            "cinevault_discover_hero_menu_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&cache_dir);
        let mut cache = ImageCache::new(cache_dir.clone()).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();

        let items = vec![sample_item("tt7770001", "movie", false, "Blade Runner 2049")];
        let statuses = LibraryStatusIndex::default();
        let mut hero_index = 0usize;
        let mut hovered_card_id: Option<String> = None;

        let collect_rects = |shapes: &[egui::epaint::ClippedShape]| -> Vec<(String, Rect)> {
            fn walk(shape: &Shape, out: &mut Vec<(String, Rect)>) {
                match shape {
                    Shape::Vec(children) => {
                        for ch in children {
                            walk(ch, out);
                        }
                    }
                    Shape::Text(ts) if !ts.galley.text().is_empty() => {
                        let r = Rect::from_min_size(ts.pos, ts.galley.size());
                        if r.is_finite() {
                            out.push((ts.galley.text().to_string(), r));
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

        let mut render_once = |events: Vec<egui::Event>| -> (Vec<egui::epaint::ClippedShape>, Option<DiscoverUiAction>) {
            let mut act = None;
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 900.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::new().fill(theme::BG_WINDOW))
                        .show(ui, |ui| {
                            act = render_discover_view(
                                ui,
                                DiscoverViewState {
                                    category: MediaCategory::All,
                                    selected_genre: MediaGenre::All,
                                    active_query: "",
                                    items: &items,
                                    watching_entries: &[],
                                    recommendation_shelves: &[],
                                    hero_index: &mut hero_index,
                                    hovered_card_id: &mut hovered_card_id,
                                    page: 1,
                                    total_pages: 1,
                                    is_loading: false,
                                    is_loading_more: false,
                                    error_message: None,
                                    library_statuses: &statuses,
                                    resolved_hero_backdrops: &HashMap::new(),
                                },
                                &mut cache,
                                &rt,
                                &tx,
                            );
                        });
                },
            );
            out.textures_delta.clear();
            (out.shapes, act)
        };

        let collect_hero_action_circles = |shapes: &[egui::epaint::ClippedShape]| -> Vec<Rect> {
            fn walk(shape: &Shape, out: &mut Vec<Rect>) {
                match shape {
                    Shape::Vec(children) => {
                        for ch in children {
                            walk(ch, out);
                        }
                    }
                    Shape::Circle(c) if (c.radius - 22.0).abs() < 1.5 => {
                        out.push(Rect::from_center_size(c.center, egui::vec2(c.radius * 2.0, c.radius * 2.0)));
                    }
                    _ => {}
                }
            }
            let mut out = Vec::new();
            for cs in shapes {
                walk(&cs.shape, &mut out);
            }
            out.sort_by(|a, b| a.left().total_cmp(&b.left()));
            out
        };

        let (shapes, _) = render_once(vec![]);
        let hero_circles = collect_hero_action_circles(&shapes);
        assert_eq!(hero_circles.len(), 2, "expected 2 circular hero action buttons, found {hero_circles:?}");
        let add_pos = hero_circles[1].center();

        for pressed in [true, false] {
            render_once(vec![
                egui::Event::PointerMoved(add_pos),
                egui::Event::PointerButton {
                    pos: add_pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        let (menu_shapes, _) = render_once(vec![]);
        let menu_rects = collect_rects(&menu_shapes);
        for status in WatchStatus::ALL {
            assert!(
                menu_rects.iter().any(|(t, _)| t == status.as_str()),
                "missing status '{}' in hero menu",
                status.as_str()
            );
        }

        let completed_pos = menu_rects
            .iter()
            .find(|(t, _)| t == "Completed")
            .unwrap()
            .1
            .center();
        let mut final_act = None;
        for pressed in [true, false] {
            let (_, act) = render_once(vec![
                egui::Event::PointerMoved(completed_pos),
                egui::Event::PointerButton {
                    pos: completed_pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
            if act.is_some() {
                final_act = act;
            }
        }
        assert!(matches!(
            final_act,
            Some(DiscoverUiAction::SetStatus(_, WatchStatus::Completed))
        ));

        let _ = std::fs::remove_dir_all(&cache_dir);
    }

    #[test]
    fn hero_dimensions_margins_carousel_baseline_and_artwork_framing() {
        let hero_h = discover_hero_height(900.0);
        assert!((hero_h - 414.0).abs() < f32::EPSILON);
        assert!((HERO_SIDE_PAD - 36.0).abs() < f32::EPSILON);
        assert!((SECTION_SIDE_PAD - 36.0).abs() < f32::EPSILON);
        assert!((TOP_BAR_CLEARANCE - 76.0).abs() < f32::EPSILON);

        let active_rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(821.44, hero_h));

        // 16:9 widescreen backdrop cover framing (focal_x = 0.58, focal_y = 0.25)
        let bd_uv = compute_landscape_cover_uv(egui::vec2(1280.0, 720.0), active_rect, 0.58, 0.25);
        let expected_bd_h = (1280.0_f32 / 720.0) / (821.44_f32 / hero_h);
        assert!((bd_uv.left() - 0.0).abs() < 1e-4);
        assert!((bd_uv.right() - 1.0).abs() < 1e-4);
        assert!((bd_uv.top() - (1.0 - expected_bd_h) * 0.25).abs() < 1e-4);
        assert!((bd_uv.height() - expected_bd_h).abs() < 1e-4);

        // Render discover view with 5 spotlight items (1 active + 4 cascading posters behind right edge)
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let cache_dir = std::env::temp_dir().join(format!(
            "cinevault_discover_hero_align_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&cache_dir);
        let mut cache = ImageCache::new(cache_dir.clone()).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();

        let make_dummy_img = |w: usize, h: usize| crate::models::DecodedImage {
            width: w,
            height: h,
            rgba: vec![255; w * h * 4],
        };
        let anime_banner_url = "https://s4.anilist.co/file/anilistcdn/media/anime/banner/21-test.jpg";
        cache.on_image_ready(
            &ctx,
            format!("ambient_blur:/movie_poster.jpg"),
            Ok(make_dummy_img(64, 96)),
        );
        cache.on_image_ready(
            &ctx,
            crate::image_cache::make_cache_key("w1280", "/series_backdrop.jpg"),
            Ok(make_dummy_img(1280, 720)),
        );
        cache.on_image_ready(
            &ctx,
            crate::image_cache::make_cache_key("w1280", anime_banner_url),
            Ok(make_dummy_img(1920, 400)),
        );
        cache.on_image_ready(
            &ctx,
            format!("ambient_blur:{anime_banner_url}"),
            Ok(make_dummy_img(96, 24)),
        );
        cache.on_image_ready(
            &ctx,
            format!("ambient_blur:/movie4_poster.jpg"),
            Ok(make_dummy_img(64, 96)),
        );
        cache.on_image_ready(
            &ctx,
            crate::image_cache::make_cache_key("w1280", "/series5_backdrop.jpg"),
            Ok(make_dummy_img(1280, 720)),
        );
        for poster in [
            "/movie_poster.jpg",
            "/series_poster.jpg",
            "/anime_poster.jpg",
            "/movie4_poster.jpg",
            "/series5_poster.jpg",
        ] {
            cache.on_image_ready(
                &ctx,
                crate::image_cache::make_cache_key("w500", poster),
                Ok(make_dummy_img(342, 513)),
            );
        }

        let movie_amb_tid = cache
            .get_cached("ambient_blur", "/movie_poster.jpg")
            .expect("missing cached movie ambient_blur");
        let movie_poster_tid = cache
            .get_cached("w500", "/movie_poster.jpg")
            .expect("missing cached movie poster");
        let series_hero_tid = cache
            .get_cached("w1280", "/series_backdrop.jpg")
            .expect("missing cached series w1280");
        let anime_hero_tid = cache
            .get_cached("w1280", anime_banner_url)
            .expect("missing cached anime panoramic w1280");
        let anime_amb_tid = cache
            .get_cached("ambient_blur", anime_banner_url)
            .expect("missing cached anime ambient_blur");

        let mut movie_hero = sample_item("tt8880001", "movie", false, "Movie Ambient Hero");
        movie_hero.poster_path = "/movie_poster.jpg".to_string();
        let mut series_hero = sample_item("tt8880002", "tv", false, "Series Widescreen Hero");
        series_hero.backdrop_path = "/series_backdrop.jpg".to_string();
        series_hero.poster_path = "/series_poster.jpg".to_string();
        let mut anime_hero = sample_item("tt8880003", "tv", true, "Anime Panoramic Hero");
        anime_hero.backdrop_path = anime_banner_url.to_string();
        anime_hero.poster_path = "/anime_poster.jpg".to_string();
        let mut movie4_hero = sample_item("tt8880004", "movie", false, "Sci-Fi Fourth Slide");
        movie4_hero.poster_path = "/movie4_poster.jpg".to_string();
        let mut series5_hero = sample_item("tt8880005", "tv", false, "Thriller Fifth Slide");
        series5_hero.backdrop_path = "/series5_backdrop.jpg".to_string();
        series5_hero.poster_path = "/series5_poster.jpg".to_string();
        let items = vec![movie_hero, series_hero, anime_hero, movie4_hero, series5_hero];
        let statuses = LibraryStatusIndex::default();
        let resolved_map: HashMap<String, Option<String>> = HashMap::new();
        let mut hovered_card_id: Option<String> = None;

        let collect_rects = |shapes: &[egui::epaint::ClippedShape]| -> Vec<(String, Rect)> {
            fn walk(shape: &Shape, out: &mut Vec<(String, Rect)>) {
                match shape {
                    Shape::Vec(children) => {
                        for ch in children {
                            walk(ch, out);
                        }
                    }
                    Shape::Text(ts) if !ts.galley.text().is_empty() => {
                        let r = Rect::from_min_size(ts.pos, ts.galley.size());
                        if r.is_finite() {
                            out.push((ts.galley.text().to_string(), r));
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

        let collect_textured_rects =
            |shapes: &[egui::epaint::ClippedShape]| -> Vec<(Rect, Rect, egui::TextureId)> {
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

        let run_discover = |hero_index: &mut usize,
                            cache: &mut ImageCache,
                            hovered: &mut Option<String>,
                            events: Vec<egui::Event>| {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 900.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::new().fill(theme::BG_WINDOW))
                        .show(ui, |ui| {
                            render_discover_view(
                                ui,
                                DiscoverViewState {
                                    category: MediaCategory::All,
                                    selected_genre: MediaGenre::All,
                                    active_query: "",
                                    items: &items,
                                    watching_entries: &[],
                                    recommendation_shelves: &[],
                                    hero_index,
                                    hovered_card_id: hovered,
                                    page: 1,
                                    total_pages: 1,
                                    is_loading: false,
                                    is_loading_more: false,
                                    error_message: None,
                                    library_statuses: &statuses,
                                    resolved_hero_backdrops: &resolved_map,
                                },
                                cache,
                                &rt,
                                &tx,
                            );
                        });
                },
            );
            let rects = collect_rects(&out.shapes);
            let textured = collect_textured_rects(&out.shapes);
            let mut circles = Vec::new();
            fn walk_circles(shape: &Shape, out: &mut Vec<Rect>) {
                match shape {
                    Shape::Vec(children) => {
                        for ch in children {
                            walk_circles(ch, out);
                        }
                    }
                    Shape::Circle(c) if (c.radius - 22.0).abs() < 1.5 => {
                        out.push(Rect::from_center_size(
                            c.center,
                            egui::vec2(c.radius * 2.0, c.radius * 2.0),
                        ));
                    }
                    _ => {}
                }
            }
            for cs in &out.shapes {
                walk_circles(&cs.shape, &mut circles);
            }
            circles.sort_by(|a, b| a.left().total_cmp(&b.left()));
            out.textures_delta.clear();
            (rects, textured, circles)
        };

        for idx in 0..3 {
            let mut hero_index = idx;
            let (rects, textured, hero_circles) = run_discover(&mut hero_index, &mut cache, &mut hovered_card_id, vec![]);

            let hero_textures: Vec<(Rect, Rect, egui::TextureId)> = textured
                .into_iter()
                .filter(|(r, _, _)| r.top() >= TOP_BAR_CLEARANCE - 1.0 && r.bottom() <= TOP_BAR_CLEARANCE + hero_h + 2.0)
                .collect();
            let (card4_rect, card4_uv, _) = hero_textures[0];
            let (card3_rect, card3_uv, _) = hero_textures[1];
            let (card2_rect, card2_uv, _) = hero_textures[2];
            let (card1_rect, card1_uv, _) = hero_textures[3];
            let (art_rect, art_uv, art_tid) = hero_textures[4];

            // Verify deck proportions & 36.0px page margins
            let expected_row_w = 1280.0 - HERO_SIDE_PAD * 2.0;
            let expected_active_w = expected_row_w * 0.78;
            assert!((art_rect.left() - HERO_SIDE_PAD).abs() < 1.0);
            assert!((art_rect.top() - TOP_BAR_CLEARANCE).abs() < 1.0);
            assert!((art_rect.width() - expected_active_w).abs() < 1.5);
            assert!((art_rect.height() - hero_h).abs() < 1.0);

            let full_uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
            let cards_front_to_back = [
                (card1_rect, card1_uv, 0.93_f32, art_rect.right(), "Card +1"),
                (card2_rect, card2_uv, 0.86_f32, card1_rect.right(), "Card +2"),
                (card3_rect, card3_uv, 0.79_f32, card2_rect.right(), "Card +3"),
                (card4_rect, card4_uv, 0.72_f32, card3_rect.right(), "Card +4"),
            ];
            for (rect, uv, scale, prev_right, label) in cards_front_to_back {
                assert!((rect.height() - hero_h * scale).abs() < 1.0, "{label} height mismatch");
                assert!(rect.left() < prev_right, "{label} must tuck under card ahead");
                assert!(rect.right() > prev_right, "{label} must peek out past card ahead");
                assert_eq!(uv, full_uv, "{label} must use full uncropped poster UVs");
            }
            assert!(
                (card4_rect.right() - (1280.0 - HERO_SIDE_PAD)).abs() < 1.0,
                "Card +4 must align flush with right 36px margin"
            );

            // Never render diagram annotation strings
            for forbidden in [
                "Spotlight Hero",
                "Stacked / Overlapping Card Deck Carousel",
                "Upcoming banners stacked behind / underneath",
            ] {
                assert!(
                    !rects.iter().any(|(t, _)| t.contains(forbidden)),
                    "diagram annotation '{forbidden}' must never render"
                );
            }

            match idx {
                0 => {
                    // Slide 0: PortraitAmbientBlur -> ambient blur across active_rect + mini 2:3 poster in right showcase zone
                    assert_eq!(art_tid, movie_amb_tid);
                    assert!((art_uv.min.x - 0.03).abs() < 1e-4);
                    let mini_poster = hero_textures
                        .iter()
                        .find(|(r, _, tid)| *tid == movie_poster_tid && r.width() < 300.0)
                        .expect("expected uncropped 2:3 mini poster in right showcase zone");
                    let content_w = (art_rect.width() * 0.54).clamp(270.0, 440.0);
                    let left_text_end = art_rect.left() + 26.0 + content_w;
                    assert!(
                        mini_poster.0.left() >= left_text_end + 24.0 - 1.0,
                        "mini poster {} overlaps left text column {}",
                        mini_poster.0.left(),
                        left_text_end
                    );
                    assert!((mini_poster.0.width() / mini_poster.0.height() - (2.0 / 3.0)).abs() < 0.02);
                }
                1 => {
                    // Slide 1: LandscapeFill -> 16:9 w1280 cover across active_rect
                    assert_eq!(art_tid, series_hero_tid);
                    let expected_uv = compute_landscape_cover_uv(
                        egui::vec2(1280.0, 720.0),
                        art_rect,
                        0.58,
                        0.25,
                    );
                    assert!((art_uv.left() - expected_uv.left()).abs() < 1e-4);
                    assert!((art_uv.top() - expected_uv.top()).abs() < 1e-4);
                }
                _ => {
                    // Slide 2: PanoramicFitWithAmbient -> ambient blur background + full-width feathered panoramic mesh
                    assert_eq!(art_tid, anime_amb_tid);
                    let pano_mesh = hero_textures
                        .iter()
                        .find(|(_, _, tid)| *tid == anime_hero_tid)
                        .expect("expected feathered panoramic anime banner");
                    assert!((pano_mesh.0.width() - art_rect.width()).abs() < 1.5);
                    assert!((pano_mesh.0.width() / pano_mesh.0.height() - 4.8).abs() < 0.05);
                }
            }

            let title = match idx {
                0 => "Movie Ambient Hero",
                1 => "Series Widescreen Hero",
                _ => "Anime Panoramic Hero",
            };
            let title_rect = rects
                .iter()
                .find(|(t, _)| t == title)
                .expect("missing hero title")
                .1;
            let trending_rect = rects
                .iter()
                .find(|(t, _)| t == "Trending This Week")
                .expect("missing Trending This Week")
                .1;
            assert!(
                (title_rect.left() - (art_rect.left() + 26.0)).abs() <= 4.0,
                "hero title left {} != active card inset {}",
                title_rect.left(),
                art_rect.left() + 26.0
            );
            assert!(
                (trending_rect.left() - SECTION_SIDE_PAD).abs() <= 4.0,
                "trending header left {} != {}",
                trending_rect.left(),
                SECTION_SIDE_PAD
            );

            assert_eq!(hero_circles.len(), 2, "expected 2 circular hero action buttons");
            let details_rect = hero_circles[0];
            let add_rect = hero_circles[1];
            let next_rect = rects
                .iter()
                .find(|(t, _)| t == "›")
                .expect("missing right carousel next button")
                .1;
            assert!(
                details_rect.top() >= art_rect.top()
                    && details_rect.bottom() <= art_rect.bottom() - 20.0
                    && add_rect.top() >= art_rect.top()
                    && add_rect.bottom() <= art_rect.bottom() - 20.0,
                "hero circular buttons must render without vertical clipping inside active card"
            );
            assert!(
                (details_rect.center().y - next_rect.center().y).abs() < 3.0,
                "carousel baseline {} != action button center {}",
                next_rect.center().y,
                details_rect.center().y
            );
            assert!(
                next_rect.right() <= art_rect.right() - 26.0,
                "carousel next button {} exceeds active card right inset {}",
                next_rect.right(),
                art_rect.right() - 26.0
            );
        }

        // Verify clicking ›, ‹, peeking Card +1, and peeking Card +4 advances hero_index cleanly
        let mut click_idx = 0usize;
        let click_at = |hero_index: &mut usize, cache: &mut ImageCache, hovered: &mut Option<String>, pos: Pos2| {
            for pressed in [true, false] {
                run_discover(
                    hero_index,
                    cache,
                    hovered,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
        };

        let (rects0, tex0, _) = run_discover(&mut click_idx, &mut cache, &mut hovered_card_id, vec![]);
        let next_pos = rects0.iter().find(|(t, _)| t == "›").unwrap().1.center();
        let prev_pos = rects0.iter().find(|(t, _)| t == "‹").unwrap().1.center();
        let hero_tex0: Vec<_> = tex0
            .into_iter()
            .filter(|(r, _, _)| r.top() >= TOP_BAR_CLEARANCE - 1.0 && r.bottom() <= TOP_BAR_CLEARANCE + hero_h + 2.0)
            .collect();
        let peek4_rect = hero_tex0[0].0;
        let peek3_rect = hero_tex0[1].0;
        let peek1_rect = hero_tex0[3].0;
        let active0_rect = hero_tex0[4].0;

        click_at(&mut click_idx, &mut cache, &mut hovered_card_id, next_pos);
        assert_eq!(click_idx, 1);
        click_at(&mut click_idx, &mut cache, &mut hovered_card_id, prev_pos);
        assert_eq!(click_idx, 0);

        let peek1_pos = Pos2::new((active0_rect.right() + peek1_rect.right()) * 0.5, peek1_rect.center().y);
        click_at(&mut click_idx, &mut cache, &mut hovered_card_id, peek1_pos);
        assert_eq!(click_idx, 1);

        // Reset to 0, then click the 4th peeking poster -> advances hero_index by 4 (to 4)
        click_idx = 0;
        run_discover(&mut click_idx, &mut cache, &mut hovered_card_id, vec![]);
        let peek4_pos = Pos2::new((peek3_rect.right() + peek4_rect.right()) * 0.5, peek4_rect.center().y);
        click_at(&mut click_idx, &mut cache, &mut hovered_card_id, peek4_pos);
        assert_eq!(click_idx, 4);

        let _ = std::fs::remove_dir_all(&cache_dir);
    }

    #[test]
    fn hero_deck_slide_left_and_zoom_transition_animates_smoothly() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let cache_dir = std::env::temp_dir().join("cinevault_hero_deck_anim_test");
        let _ = std::fs::remove_dir_all(&cache_dir);
        let mut cache = ImageCache::new(cache_dir.clone()).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();

        let make_dummy_img = |w: usize, h: usize| crate::models::DecodedImage {
            width: w,
            height: h,
            rgba: vec![255; w * h * 4],
        };
        let mut items = Vec::new();
        for i in 0..4 {
            let poster = format!("/hero_anim_poster_{i}.jpg");
            let backdrop = format!("/hero_anim_backdrop_{i}.jpg");
            cache.on_image_ready(
                &ctx,
                crate::image_cache::make_cache_key("w1280", &backdrop),
                Ok(make_dummy_img(1280, 720)),
            );
            cache.on_image_ready(
                &ctx,
                crate::image_cache::make_cache_key("w500", &poster),
                Ok(make_dummy_img(342, 513)),
            );
            let mut it = sample_item(
                &format!("tt99000{i}"),
                "movie",
                false,
                &format!("Hero Banner {i}"),
            );
            it.poster_path = poster;
            it.backdrop_path = backdrop;
            items.push(it);
        }
        let item_refs: Vec<&MediaItem> = items.iter().collect();
        let resolved_map: HashMap<String, Option<String>> = HashMap::new();

        let mut hero_index = 0usize;
        let viewport = Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 720.0));
        let anim_id = egui::Id::unique("discover_hero_deck_anim");

        let collect_text_rects = |shapes: &[egui::epaint::ClippedShape]| -> Vec<(String, Rect)> {
            fn walk(shape: &Shape, out: &mut Vec<(String, Rect)>) {
                match shape {
                    Shape::Vec(children) => {
                        for ch in children {
                            walk(ch, out);
                        }
                    }
                    Shape::Text(ts) if !ts.galley.text().is_empty() => {
                        out.push((ts.galley.text().to_string(), ts.visual_bounding_rect()));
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

        let mut run_deck = |hero_idx: &mut usize, events: Vec<egui::Event>| {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(viewport),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let cur = *hero_idx % item_refs.len();
                        let _ = render_stacked_hero_deck(
                            ui,
                            &item_refs,
                            cur,
                            None,
                            hero_idx,
                            &resolved_map,
                            &mut cache,
                            &rt,
                            &tx,
                        );
                    });
                },
            );
            let rects = collect_text_rects(&out.shapes);
            let mut clipped_bounds = Vec::new();
            fn walk_tex(shape: &Shape, clip: Rect, out: &mut Vec<Rect>) {
                match shape {
                    Shape::Vec(children) => {
                        for ch in children {
                            walk_tex(ch, clip, out);
                        }
                    }
                    Shape::Rect(rs) if rs.fill_texture_id() != egui::TextureId::default() => {
                        out.push(rs.rect.intersect(clip));
                    }
                    _ => {}
                }
            }
            for cs in &out.shapes {
                walk_tex(&cs.shape, cs.clip_rect, &mut clipped_bounds);
            }
            out.textures_delta.clear();
            (rects, clipped_bounds)
        };

        // 1. Initial resting frame -> locate › button
        let _ = run_deck(&mut hero_index, vec![]);
        let (rects, _) = run_deck(&mut hero_index, vec![]);
        let next_pos = rects
            .iter()
            .find(|(t, _)| t == "›")
            .expect("missing › button")
            .1
            .center();

        // 2. Click › -> transitions 0 -> 1 and starts HeroDeckAnimState
        for pressed in [true, false] {
            let _ = run_deck(
                &mut hero_index,
                vec![
                    egui::Event::PointerMoved(next_pos),
                    egui::Event::PointerButton {
                        pos: next_pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        assert_eq!(hero_index, 1);
        let anim = ctx
            .data(|d| d.get_temp::<HeroDeckAnimState>(anim_id))
            .expect("HeroDeckAnimState should be created on tab advance");
        assert_eq!(anim.from_idx, 0);
        assert_eq!(anim.to_idx, 1);
        assert!(anim.forward);
        assert!(anim.from_source_rect.is_some());

        // 3. Mid-animation (150ms of 300ms) -> stays active and clipped within row_rect bounds
        ctx.data_mut(|d| {
            if let Some(mut s) = d.get_temp::<HeroDeckAnimState>(anim_id) {
                s.started_at = std::time::Instant::now() - std::time::Duration::from_millis(150);
                d.insert_temp(anim_id, s);
            }
        });
        let (_, mid_tex_bounds) = run_deck(&mut hero_index, vec![]);
        assert!(
            ctx.data(|d| d.get_temp::<HeroDeckAnimState>(anim_id))
                .is_some(),
            "animation should still be active at 150ms"
        );
        assert!(!mid_tex_bounds.is_empty());
        for b in mid_tex_bounds {
            assert!(
                b.left() >= HERO_SIDE_PAD - 1.0 && b.right() <= viewport.width() - HERO_SIDE_PAD + 1.0,
                "mid-flight hero card bled past row_rect side margins: {b:?}"
            );
        }

        // 4. Complete animation (>= 320ms elapsed) -> clears temp state cleanly
        ctx.data_mut(|d| {
            if let Some(mut s) = d.get_temp::<HeroDeckAnimState>(anim_id) {
                s.started_at = std::time::Instant::now() - std::time::Duration::from_millis(320);
                d.insert_temp(anim_id, s);
            }
        });
        let _ = run_deck(&mut hero_index, vec![]);
        assert!(
            ctx.data(|d| d.get_temp::<HeroDeckAnimState>(anim_id))
                .is_none(),
            "animation state should be removed after 300ms"
        );

        let _ = std::fs::remove_dir_all(&cache_dir);
    }

    #[test]
    fn hero_deck_autoplay_advances_after_five_seconds_and_pauses_on_hover() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let cache_dir = std::env::temp_dir().join("cinevault_hero_autoplay_test");
        let _ = std::fs::remove_dir_all(&cache_dir);
        let mut cache = ImageCache::new(cache_dir.clone()).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();
        let library_index = LibraryStatusIndex::default();

        let items: Vec<MediaItem> = (0..4)
            .map(|i| sample_item(&format!("tt99100{i}"), "movie", false, &format!("Autoplay {i}")))
            .collect();

        let mut hero_index = 0usize;
        let mut hovered_card_id: Option<String> = None;
        let viewport = Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 900.0));
        let anim_id = egui::Id::unique("discover_hero_deck_anim");
        let autoplay_id = egui::Id::unique("discover_hero_autoplay_state");

        let mut run_discover = |hero_idx: &mut usize, events: Vec<egui::Event>| {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(viewport),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        render_discover_view(
                            ui,
                            DiscoverViewState {
                                category: MediaCategory::All,
                                selected_genre: MediaGenre::All,
                                active_query: "",
                                items: &items,
                                watching_entries: &[],
                                recommendation_shelves: &[],
                                hero_index: hero_idx,
                                hovered_card_id: &mut hovered_card_id,
                                page: 1,
                                total_pages: 1,
                                is_loading: false,
                                is_loading_more: false,
                                error_message: None,
                                library_statuses: &library_index,
                                resolved_hero_backdrops: &HashMap::new(),
                            },
                            &mut cache,
                            &rt,
                            &tx,
                        );
                    });
                },
            );
            out.textures_delta.clear();
        };

        // 1. Initial frame initializes HeroAutoplayState at hero_index = 0
        run_discover(&mut hero_index, vec![]);
        assert_eq!(hero_index, 0);

        // 2. Backdate last_advance_at >= 5s with no pointer hover -> auto-advances 0 -> 1 & starts animation
        ctx.data_mut(|d| {
            if let Some(mut ap) = d.get_temp::<HeroAutoplayState>(autoplay_id) {
                ap.last_advance_at = std::time::Instant::now() - std::time::Duration::from_secs(6);
                d.insert_temp(autoplay_id, ap);
            }
        });
        run_discover(&mut hero_index, vec![]);
        assert_eq!(hero_index, 1);
        let anim = ctx
            .data(|d| d.get_temp::<HeroDeckAnimState>(anim_id))
            .expect("autoplay advance should initiate HeroDeckAnimState");
        assert_eq!((anim.from_idx, anim.to_idx), (0, 1));

        // 3. Clear animation, backdate >= 5s again, and hover pointer inside row_rect -> pauses at 1
        ctx.data_mut(|d| {
            d.remove::<HeroDeckAnimState>(anim_id);
            if let Some(mut ap) = d.get_temp::<HeroAutoplayState>(autoplay_id) {
                ap.last_advance_at = std::time::Instant::now() - std::time::Duration::from_secs(6);
                d.insert_temp(autoplay_id, ap);
            }
        });
        run_discover(
            &mut hero_index,
            vec![egui::Event::PointerMoved(Pos2::new(300.0, 220.0))],
        );
        assert_eq!(hero_index, 1, "autoplay must pause while hovering hero deck");

        let _ = std::fs::remove_dir_all(&cache_dir);
    }

    #[test]
    fn recommendation_shelves_render_below_continue_watching_filter_completed_and_emit_browse_genre() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let cache_dir = std::env::temp_dir().join(format!(
            "cinevault_discover_rec_shelf_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&cache_dir);
        let mut cache = ImageCache::new(cache_dir.clone()).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();

        let items = vec![sample_item("tt3000001", "movie", false, "Trending Hero")];
        let cw_entry = sample_item("tt3000002", "movie", false, "Dune")
            .to_library_entry(WatchStatus::Watching);
        let watching_entries = vec![cw_entry];

        let mut completed_rec = sample_item("tt3000003", "movie", false, "Completed SciFi");
        completed_rec.genres = vec!["Sci-Fi".to_string()];
        let mut visible_rec = sample_item("tt3000004", "movie", false, "Arrival");
        visible_rec.genres = vec!["Sci-Fi".to_string()];
        let mut extra_recs: Vec<MediaItem> = (5..15)
            .map(|i| sample_item(&format!("tt30000{i:02}"), "movie", false, &format!("SciFi Pick {i}")))
            .collect();
        let mut shelf_items = vec![completed_rec, visible_rec];
        shelf_items.append(&mut extra_recs);

        let shelves = vec![RecommendationShelf {
            shelf_key: "cat:movies".to_string(),
            category: MediaCategory::Movies,
            anchor_keys: vec!["imdb:tt3000002".to_string()],
            anchor_titles: vec!["Dune".to_string()],
            genre: Some(MediaGenre::SciFi),
            heading: "More Sci-Fi Like Dune".to_string(),
            items: shelf_items,
        }];

        let mut statuses = LibraryStatusIndex::default();
        statuses
            .by_imdb
            .insert("tt3000003".to_string(), WatchStatus::Completed);

        let mut hero_index = 0usize;
        let mut hovered_card_id: Option<String> = None;

        let collect_text_rects = |shapes: &[egui::epaint::ClippedShape]| -> Vec<(String, Rect)> {
            fn walk(shape: &Shape, out: &mut Vec<(String, Rect)>) {
                match shape {
                    Shape::Vec(children) => {
                        for ch in children {
                            walk(ch, out);
                        }
                    }
                    Shape::Text(ts) if !ts.galley.text().is_empty() => {
                        let r = Rect::from_min_size(ts.pos, ts.galley.size());
                        if r.is_finite() {
                            out.push((ts.galley.text().to_string(), r));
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

        let mut render_with = |active_query: &str,
                               selected_genre: MediaGenre,
                               events: Vec<egui::Event>| {
            let mut act = None;
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 1400.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::new().fill(theme::BG_WINDOW))
                        .show(ui, |ui| {
                            act = render_discover_view(
                                ui,
                                DiscoverViewState {
                                    category: MediaCategory::All,
                                    selected_genre,
                                    active_query,
                                    items: &items,
                                    watching_entries: &watching_entries,
                                    recommendation_shelves: &shelves,
                                    hero_index: &mut hero_index,
                                    hovered_card_id: &mut hovered_card_id,
                                    page: 1,
                                    total_pages: 1,
                                    is_loading: false,
                                    is_loading_more: false,
                                    error_message: None,
                                    library_statuses: &statuses,
                                    resolved_hero_backdrops: &HashMap::new(),
                                },
                                &mut cache,
                                &rt,
                                &tx,
                            );
                        });
                },
            );
            let rects = collect_text_rects(&out.shapes);
            out.textures_delta.clear();
            (rects, act)
        };

        // 1. Default browse mode shows shelf below Continue Watching and above Trending This Week
        let (rects, _) = render_with("", MediaGenre::All, vec![]);
        let cw_y = rects
            .iter()
            .find(|(t, _)| t == "Continue Watching")
            .expect("missing Continue Watching")
            .1
            .top();
        let rec_y = rects
            .iter()
            .find(|(t, _)| t == "More Sci-Fi Like Dune")
            .expect("missing recommendation shelf heading")
            .1
            .top();
        let trending_y = rects
            .iter()
            .find(|(t, _)| t == "Trending This Week")
            .expect("missing Trending This Week")
            .1
            .top();
        assert!(cw_y < rec_y && rec_y < trending_y);
        assert!(!rects.iter().any(|(t, _)| t == "Completed SciFi"));
        assert!(!rects.iter().any(|(t, _)| t == "Arrival"));

        // 2. Clicking "See all Sci-Fi →" emits BrowseGenre(SciFi)
        let see_all_pos = rects
            .iter()
            .find(|(t, _)| t == "See all Sci-Fi →")
            .expect("missing See all Sci-Fi → link")
            .1
            .center();
        render_with("", MediaGenre::All, vec![egui::Event::PointerMoved(see_all_pos)]);
        render_with(
            "",
            MediaGenre::All,
            vec![
                egui::Event::PointerMoved(see_all_pos),
                egui::Event::PointerButton {
                    pos: see_all_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        let (_, click_act) = render_with(
            "",
            MediaGenre::All,
            vec![
                egui::Event::PointerMoved(see_all_pos),
                egui::Event::PointerButton {
                    pos: see_all_pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert!(matches!(
            click_act,
            Some(DiscoverUiAction::BrowseGenre(MediaGenre::SciFi))
        ));

        // 3. Hidden when searching or when selected_genre != All
        let (search_rects, _) = render_with("Dune", MediaGenre::All, vec![]);
        assert!(!search_rects.iter().any(|(t, _)| t == "More Sci-Fi Like Dune"));
        let (genre_rects, _) = render_with("", MediaGenre::SciFi, vec![]);
        assert!(!genre_rects.iter().any(|(t, _)| t == "More Sci-Fi Like Dune"));

        let _ = std::fs::remove_dir_all(&cache_dir);
    }

    #[test]
    fn discover_hover_zoom_keeps_grid_positions_fixed_and_paints_above_neighbors() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let cache_dir = std::env::temp_dir().join(format!(
            "cinevault_discover_zoom_zorder_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&cache_dir);
        let mut cache = ImageCache::new(cache_dir.clone()).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();
        let statuses = LibraryStatusIndex::default();

        let items = vec![
            sample_item("tt8000001", "movie", false, "Left Card"),
            sample_item("tt8000002", "movie", false, "Right Card"),
        ];
        let mut hero_index = 0usize;
        let mut hovered_card_id: Option<String> = None;

        let collect_card_rects_in_order = |shapes: &[egui::epaint::ClippedShape]| -> Vec<Rect> {
            fn walk(shape: &Shape, out: &mut Vec<Rect>) {
                match shape {
                    Shape::Vec(children) => {
                        for ch in children {
                            walk(ch, out);
                        }
                    }
                    Shape::Rect(rs)
                        if rs.fill == Color32::from_rgb(0x16, 0x1C, 0x29)
                            && rs.rect.width() > 150.0
                            && rs.rect.width() < 260.0 =>
                    {
                        out.push(rs.rect);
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

        let mut render = |time: f64, events: Vec<egui::Event>| -> Vec<Rect> {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 1200.0))),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::new().fill(theme::BG_WINDOW))
                        .show(ui, |ui| {
                            render_discover_view(
                                ui,
                                DiscoverViewState {
                                    category: MediaCategory::All,
                                    selected_genre: MediaGenre::All,
                                    active_query: "",
                                    items: &items,
                                    watching_entries: &[],
                                    recommendation_shelves: &[],
                                    hero_index: &mut hero_index,
                                    hovered_card_id: &mut hovered_card_id,
                                    page: 1,
                                    total_pages: 1,
                                    is_loading: false,
                                    is_loading_more: false,
                                    error_message: None,
                                    library_statuses: &statuses,
                                    resolved_hero_backdrops: &HashMap::new(),
                                },
                                &mut cache,
                                &rt,
                                &tx,
                            );
                        });
                },
            );
            let rects = collect_card_rects_in_order(&out.shapes);
            out.textures_delta.clear();
            rects
        };

        // 1. Resting frame: 2 grid cards rendered left-to-right at base size
        let rest_rects = render(0.0, vec![]);
        assert_eq!(rest_rects.len(), 2, "expected 2 resting grid cards, got {rest_rects:?}");
        let left_base = rest_rects[0];
        let right_base = rest_rects[1];
        assert!(left_base.right() < right_base.left());

        // 2. Hover left card and advance past 0.14s animation duration
        let hover_pos = left_base.center();
        let _ = render(1.0, vec![egui::Event::PointerMoved(hover_pos)]);
        let hovered_rects = render(1.3, vec![egui::Event::PointerMoved(hover_pos)]);
        assert_eq!(hovered_rects.len(), 2, "expected 2 grid cards on hover, got {hovered_rects:?}");

        // Right card did NOT shift at all, and paints FIRST (underneath)
        assert!(
            (hovered_rects[0].left() - right_base.left()).abs() < 0.5
                && (hovered_rects[0].top() - right_base.top()).abs() < 0.5
                && (hovered_rects[0].width() - right_base.width()).abs() < 0.5,
            "right neighbor shifted or painted out of order: {:?} vs {:?}",
            hovered_rects[0],
            right_base
        );

        // Hovered left card paints LAST (on top of neighbor) and is ~1.06x enlarged around its base center
        let zoomed_left = hovered_rects[1];
        assert!(
            (zoomed_left.width() - left_base.width() * crate::ui::poster_card::DISCOVER_HOVER_ZOOM_SCALE).abs() < 1.5,
            "expected ~1.06x width, got {} vs base {}",
            zoomed_left.width(),
            left_base.width()
        );
        assert!(
            (zoomed_left.center().x - left_base.center().x).abs() < 0.5
                && (zoomed_left.center().y - left_base.center().y).abs() < 0.5,
            "zoomed card center {:?} drifted from base {:?}",
            zoomed_left.center(),
            left_base.center()
        );

        let _ = std::fs::remove_dir_all(&cache_dir);
    }

    #[test]
    fn discover_grid_and_recommendation_shelves_apply_24px_col_and_26px_row_spacing() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let cache_dir = std::env::temp_dir().join(format!(
            "cinevault_discover_spacing_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&cache_dir);
        let mut cache = ImageCache::new(cache_dir.clone()).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();
        let statuses = LibraryStatusIndex::default();

        // 8 trending items -> 6 in Row 1 + 2 in Row 2 at 1280px
        let items: Vec<MediaItem> = (1..=8)
            .map(|i| sample_item(&format!("tt810000{i}"), "movie", false, &format!("Grid {i}")))
            .collect();
        let rec_items: Vec<MediaItem> = (1..=3)
            .map(|i| sample_item(&format!("tt820000{i}"), "movie", false, &format!("Rec {i}")))
            .collect();
        let shelves = vec![RecommendationShelf {
            shelf_key: "cat:movies".to_string(),
            category: MediaCategory::Movies,
            anchor_keys: vec!["imdb:tt8100001".to_string()],
            anchor_titles: vec!["Grid 1".to_string()],
            genre: Some(MediaGenre::SciFi),
            heading: "More Sci-Fi Like Grid 1".to_string(),
            items: rec_items,
        }];
        let mut hero_index = 0usize;
        let mut hovered_card_id: Option<String> = None;

        let mut out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 1600.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(theme::BG_WINDOW))
                    .show(ui, |ui| {
                        render_discover_view(
                            ui,
                            DiscoverViewState {
                                category: MediaCategory::All,
                                selected_genre: MediaGenre::All,
                                active_query: "",
                                items: &items,
                                watching_entries: &[],
                                recommendation_shelves: &shelves,
                                hero_index: &mut hero_index,
                                hovered_card_id: &mut hovered_card_id,
                                page: 1,
                                total_pages: 1,
                                is_loading: false,
                                is_loading_more: false,
                                error_message: None,
                                library_statuses: &statuses,
                                resolved_hero_backdrops: &HashMap::new(),
                            },
                            &mut cache,
                            &rt,
                            &tx,
                        );
                    });
            },
        );
        let mut card_rects = Vec::new();
        fn walk_cards(shape: &Shape, out: &mut Vec<Rect>) {
            match shape {
                Shape::Vec(children) => {
                    for ch in children {
                        walk_cards(ch, out);
                    }
                }
                Shape::Rect(rs)
                    if rs.fill == Color32::from_rgb(0x16, 0x1C, 0x29)
                        && rs.rect.width() > 150.0
                        && rs.rect.width() < 260.0 =>
                {
                    out.push(rs.rect);
                }
                _ => {}
            }
        }
        for cs in &out.shapes {
            walk_cards(&cs.shape, &mut card_rects);
        }
        out.textures_delta.clear();

        // 3 recommendation cards + 6 row-1 grid cards + 2 row-2 grid cards = 11 cards
        assert_eq!(card_rects.len(), 11, "got {} cards: {card_rects:?}", card_rects.len());

        // Recommendation shelf horizontal gap == 24.0px
        let rec_gap = card_rects[1].left() - card_rects[0].right();
        assert!(
            (rec_gap - TRENDING_SPACING).abs() < 1.0,
            "rec shelf horizontal gap {rec_gap} != {TRENDING_SPACING}"
        );

        // Trending Row 1 horizontal gap == 24.0px
        let grid_col_gap = card_rects[4].left() - card_rects[3].right();
        assert!(
            (grid_col_gap - TRENDING_SPACING).abs() < 1.0,
            "grid horizontal gap {grid_col_gap} != {TRENDING_SPACING}"
        );

        // Trending Row 2 vertical gap below Row 1 == 26.0px
        let grid_row_gap = card_rects[9].top() - card_rects[3].bottom();
        assert!(
            (grid_row_gap - TRENDING_ROW_SPACING).abs() < 1.0,
            "grid row gap {grid_row_gap} != {TRENDING_ROW_SPACING}"
        );

        let _ = std::fs::remove_dir_all(&cache_dir);
    }

    #[test]
    fn horizontal_recommendation_shelf_never_emits_scrollbar_in_any_state() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let cache_dir = std::env::temp_dir().join(format!(
            "cinevault_discover_no_hscroll_bar_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&cache_dir);
        let mut cache = ImageCache::new(cache_dir.clone()).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();

        let rec_items: Vec<MediaItem> = (1..=12)
            .map(|i| sample_item(&format!("tt83000{i:02}"), "movie", false, &format!("Rec {i}")))
            .collect();
        let shelf = RecommendationShelf {
            shelf_key: "cat:movies".to_string(),
            category: MediaCategory::Movies,
            anchor_keys: vec!["imdb:tt8300000".to_string()],
            anchor_titles: vec!["Anchor".to_string()],
            genre: Some(MediaGenre::SciFi),
            heading: "More Sci-Fi Like Anchor".to_string(),
            items: rec_items.clone(),
        };
        let statuses = LibraryStatusIndex::default();
        let mut hovered_card_id: Option<String> = None;

        let find_scrollbar_like_rects = |shapes: &[egui::epaint::ClippedShape]| -> Vec<Rect> {
            fn walk(shape: &Shape, out: &mut Vec<Rect>) {
                match shape {
                    Shape::Vec(children) => {
                        for ch in children {
                            walk(ch, out);
                        }
                    }
                    Shape::Rect(rs)
                        if rs.fill.a() > 0
                            && rs.rect.width() >= 40.0
                            && rs.rect.height() > 0.5
                            && rs.rect.height() <= 14.0 =>
                    {
                        out.push(rs.rect);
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

        let mut render_shelf = |time: f64, events: Vec<egui::Event>| -> (Rect, Vec<Rect>) {
            let mut shelf_rect = Rect::NOTHING;
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 600.0))),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::new().fill(theme::BG_WINDOW))
                        .show(ui, |ui| {
                            let refs: Vec<&MediaItem> = shelf.items.iter().collect();
                            shelf_rect = ui
                                .scope(|ui| {
                                    let _ = render_recommendation_shelf_row(
                                        ui,
                                        &shelf,
                                        &refs,
                                        &mut hovered_card_id,
                                        &statuses,
                                        &mut cache,
                                        &rt,
                                        &tx,
                                    );
                                })
                                .response
                                .rect;
                        });
                },
            );
            let bar_rects = find_scrollbar_like_rects(&out.shapes);
            out.textures_delta.clear();
            (shelf_rect, bar_rects)
        };

        // 1. At rest (pointer outside shelf)
        let (shelf_rect, rest_bars) = render_shelf(0.0, vec![]);
        assert!(rest_bars.is_empty(), "scrollbar emitted at rest: {rest_bars:?}");

        // 2. Hovering over a card in the shelf
        let card_pos = Pos2::new(shelf_rect.left() + 90.0, shelf_rect.center().y);
        let (_, card_hover_bars) = render_shelf(0.3, vec![egui::Event::PointerMoved(card_pos)]);
        assert!(
            card_hover_bars.is_empty(),
            "scrollbar emitted while hovering card: {card_hover_bars:?}"
        );

        // 3. Hovering directly along the bottom edge of the shelf
        let bottom_edge_pos = Pos2::new(shelf_rect.center().x, shelf_rect.bottom() - 3.0);
        let (_, edge_hover_bars) =
            render_shelf(0.6, vec![egui::Event::PointerMoved(bottom_edge_pos)]);
        assert!(
            edge_hover_bars.is_empty(),
            "scrollbar emitted while hovering bottom edge: {edge_hover_bars:?}"
        );

        // 4. Mid-scroll (nonzero horizontal scroll offset)
        let pending_id = egui::Id::unique(format!("rec_strip_pending_{}", shelf.shelf_key));
        ctx.data_mut(|d| d.insert_temp(pending_id, 260.0_f32));
        let (_, mid_scroll_bars) = render_shelf(0.9, vec![]);
        assert!(
            mid_scroll_bars.is_empty(),
            "scrollbar emitted mid-scroll: {mid_scroll_bars:?}"
        );

        let _ = std::fs::remove_dir_all(&cache_dir);
    }

    #[test]
    fn split_recommendation_heading_splits_because_youre_watching_prefix() {
        assert_eq!(
            split_recommendation_heading("Because You're Watching A & B"),
            (Some("Because You're Watching"), "A & B")
        );
        assert_eq!(
            split_recommendation_heading("  Because You're Watching   Dune: Part Two  "),
            (Some("Because You're Watching"), "Dune: Part Two")
        );
        assert_eq!(
            split_recommendation_heading("More Sci-Fi Like Dune"),
            (None, "More Sci-Fi Like Dune")
        );
        assert_eq!(
            split_recommendation_heading("Because You're Watching   "),
            (None, "Because You're Watching   ")
        );
    }

    #[test]
    fn multiple_category_shelves_emit_browse_genre_and_browse_category_without_collisions() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let cache_dir = std::env::temp_dir().join(format!(
            "cinevault_discover_multi_shelf_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&cache_dir);
        let mut cache = ImageCache::new(cache_dir.clone()).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();
        let statuses = LibraryStatusIndex::default();

        let shared_pick = sample_item("tt8400001", "movie", false, "Arrival");
        let shelves = vec![
            RecommendationShelf {
                shelf_key: "cat:movies".to_string(),
                category: MediaCategory::Movies,
                anchor_keys: vec!["imdb:tt8400100".to_string()],
                anchor_titles: vec!["Dune: Part Two".to_string()],
                genre: Some(MediaGenre::SciFi),
                heading: "Because You're Watching Dune: Part Two".to_string(),
                items: vec![shared_pick.clone()],
            },
            RecommendationShelf {
                shelf_key: "cat:web_series".to_string(),
                category: MediaCategory::WebSeries,
                anchor_keys: vec![
                    "imdb:tt8400200".to_string(),
                    "imdb:tt8400201".to_string(),
                ],
                anchor_titles: vec!["The Mentalist".to_string(), "Dark".to_string()],
                genre: None,
                heading: "Because You're Watching The Mentalist & Dark".to_string(),
                items: vec![shared_pick],
            },
        ];

        let mut hero_index = 0usize;
        let mut hovered_card_id: Option<String> = None;

        let collect_text_rects = |shapes: &[egui::epaint::ClippedShape]| -> Vec<(String, Rect)> {
            fn walk(shape: &Shape, out: &mut Vec<(String, Rect)>) {
                match shape {
                    Shape::Vec(children) => {
                        for ch in children {
                            walk(ch, out);
                        }
                    }
                    Shape::Text(ts) if !ts.galley.text().is_empty() => {
                        out.push((
                            ts.galley.text().to_string(),
                            Rect::from_min_size(ts.pos, ts.galley.size()),
                        ));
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

        let mut render = |events: Vec<egui::Event>| {
            let mut act = None;
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 1400.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::new().fill(theme::BG_WINDOW))
                        .show(ui, |ui| {
                            act = render_discover_view(
                                ui,
                                DiscoverViewState {
                                    category: MediaCategory::All,
                                    selected_genre: MediaGenre::All,
                                    active_query: "",
                                    items: &[],
                                    watching_entries: &[],
                                    recommendation_shelves: &shelves,
                                    hero_index: &mut hero_index,
                                    hovered_card_id: &mut hovered_card_id,
                                    page: 1,
                                    total_pages: 1,
                                    is_loading: false,
                                    is_loading_more: false,
                                    error_message: None,
                                    library_statuses: &statuses,
                                    resolved_hero_backdrops: &HashMap::new(),
                                },
                                &mut cache,
                                &rt,
                                &tx,
                            );
                        });
                },
            );
            let rects = collect_text_rects(&out.shapes);
            out.textures_delta.clear();
            (rects, act)
        };

        let (rects, _) = render(vec![]);
        let eyebrow_rect = rects
            .iter()
            .find(|(t, _)| t == "Because You're Watching")
            .expect("missing eyebrow text")
            .1;
        let title_rect = rects
            .iter()
            .find(|(t, _)| t == "Dune: Part Two")
            .expect("missing stacked title text")
            .1;
        assert!(
            eyebrow_rect.bottom() <= title_rect.top() + 4.0,
            "expected eyebrow ({eyebrow_rect:?}) above title ({title_rect:?})"
        );
        assert!(
            eyebrow_rect.height() < title_rect.height(),
            "expected eyebrow height ({}) < title height ({})",
            eyebrow_rect.height(),
            title_rect.height()
        );
        let genre_link_pos = rects
            .iter()
            .find(|(t, _)| t == "See all Sci-Fi →")
            .expect("missing See all Sci-Fi →")
            .1
            .center();
        let cat_link_pos = rects
            .iter()
            .find(|(t, _)| t == "See all Web Series →")
            .expect("missing See all Web Series →")
            .1
            .center();

        render(vec![egui::Event::PointerMoved(genre_link_pos)]);
        render(vec![
            egui::Event::PointerMoved(genre_link_pos),
            egui::Event::PointerButton {
                pos: genre_link_pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        let (_, genre_act) = render(vec![
            egui::Event::PointerMoved(genre_link_pos),
            egui::Event::PointerButton {
                pos: genre_link_pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        assert!(matches!(
            genre_act,
            Some(DiscoverUiAction::BrowseGenre(MediaGenre::SciFi))
        ));

        render(vec![egui::Event::PointerMoved(cat_link_pos)]);
        render(vec![
            egui::Event::PointerMoved(cat_link_pos),
            egui::Event::PointerButton {
                pos: cat_link_pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        let (_, cat_act) = render(vec![
            egui::Event::PointerMoved(cat_link_pos),
            egui::Event::PointerButton {
                pos: cat_link_pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        assert!(matches!(
            cat_act,
            Some(DiscoverUiAction::BrowseCategory(MediaCategory::WebSeries))
        ));

        let _ = std::fs::remove_dir_all(&cache_dir);
    }

    #[test]
    fn discover_hides_only_completed_and_keeps_all_other_statuses_visible() {
        let mut completed_hero = sample_item("tt4100001", "movie", false, "Completed Hero");
        completed_hero.genres = vec!["Sci-Fi".to_string()];
        let mut watching_item = sample_item("tt4100002", "movie", false, "Watching Movie");
        watching_item.genres = vec!["Sci-Fi".to_string()];
        let mut watch_later_item = sample_item("tt4100003", "movie", false, "Watch Later Movie");
        watch_later_item.genres = vec!["Sci-Fi".to_string()];
        let mut on_hold_item = sample_item("tt4100004", "tv", false, "On Hold Series");
        on_hold_item.genres = vec!["Sci-Fi".to_string()];
        let mut dropped_item = sample_item("tt4100005", "movie", false, "Dropped Movie");
        dropped_item.genres = vec!["Sci-Fi".to_string()];
        let mut unsaved_item = sample_item("tt4100006", "tv", false, "Unsaved Series");
        unsaved_item.genres = vec!["Sci-Fi".to_string()];

        let items = vec![
            completed_hero.clone(),
            watching_item.clone(),
            watch_later_item.clone(),
            on_hold_item.clone(),
            dropped_item.clone(),
            unsaved_item.clone(),
        ];

        let mut rec_completed = sample_item("tt4100011", "movie", false, "Completed Rec");
        rec_completed.genres = vec!["Sci-Fi".to_string()];
        let mut rec_watching = sample_item("tt4100012", "movie", false, "Watching Rec");
        rec_watching.genres = vec!["Sci-Fi".to_string()];
        let mut rec_later = sample_item("tt4100013", "movie", false, "Later Rec");
        rec_later.genres = vec!["Sci-Fi".to_string()];
        let mut rec_hold = sample_item("tt4100014", "movie", false, "Hold Rec");
        rec_hold.genres = vec!["Sci-Fi".to_string()];
        let mut rec_dropped = sample_item("tt4100015", "movie", false, "Dropped Rec");
        rec_dropped.genres = vec!["Sci-Fi".to_string()];
        let mut rec_unsaved = sample_item("tt4100016", "movie", false, "Unsaved Rec");
        rec_unsaved.genres = vec!["Sci-Fi".to_string()];

        let shelves = vec![RecommendationShelf {
            shelf_key: "cat:movies".to_string(),
            category: MediaCategory::Movies,
            anchor_keys: vec!["anchor".to_string()],
            anchor_titles: vec!["Anchor Film".to_string()],
            genre: Some(MediaGenre::SciFi),
            heading: "Because You're Watching Anchor Film".to_string(),
            items: vec![
                rec_completed,
                rec_watching,
                rec_later,
                rec_hold,
                rec_dropped,
                rec_unsaved,
            ],
        }];

        let mut statuses = LibraryStatusIndex::default();
        for id in ["tt4100001", "tt4100011"] {
            statuses
                .by_imdb
                .insert(id.to_string(), WatchStatus::Completed);
        }
        for id in ["tt4100002", "tt4100012"] {
            statuses
                .by_imdb
                .insert(id.to_string(), WatchStatus::Watching);
        }
        for id in ["tt4100003", "tt4100013"] {
            statuses
                .by_imdb
                .insert(id.to_string(), WatchStatus::WatchLater);
        }
        for id in ["tt4100004", "tt4100014"] {
            statuses
                .by_imdb
                .insert(id.to_string(), WatchStatus::OnHold);
        }
        for id in ["tt4100005", "tt4100015"] {
            statuses
                .by_imdb
                .insert(id.to_string(), WatchStatus::Dropped);
        }

        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let cache_dir = std::env::temp_dir().join(format!(
            "cinevault_discover_completed_only_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&cache_dir);
        let mut cache = ImageCache::new(cache_dir.clone()).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();
        let mut hero_index = 0usize;
        let mut hovered_card_id: Option<String> = None;

        // First render verifies Hero shows Watching Movie (first non-completed), NOT Completed Hero
        let mut out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1400.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let _ = render_discover_view(
                        ui,
                        DiscoverViewState {
                            category: MediaCategory::All,
                            selected_genre: MediaGenre::All,
                            active_query: "",
                            items: &items,
                            watching_entries: &[],
                            recommendation_shelves: &shelves,
                            hero_index: &mut hero_index,
                            hovered_card_id: &mut hovered_card_id,
                            page: 1,
                            total_pages: 1,
                            is_loading: false,
                            is_loading_more: false,
                            error_message: None,
                            library_statuses: &statuses,
                            resolved_hero_backdrops: &HashMap::new(),
                        },
                        &mut cache,
                        &rt,
                        &tx,
                    );
                });
            },
        );
        let texts = collect_texts(&out.shapes);
        out.textures_delta.clear();

        // Completed items are strictly hidden from Hero & Recommendation shelf
        assert!(!texts.iter().any(|t| t == "Completed Hero"));
        assert!(!texts.iter().any(|t| t == "Completed Rec"));
        // Watching item IS allowed on Hero
        assert!(texts.iter().any(|t| t == "Watching Movie"));

        // Verify visible card count on Trending grid = 5 (all except Completed)
        // and visible card count on Recommendation shelf = 5 (all except Completed)
        let card_rects: Vec<Rect> = out
            .shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                Shape::Rect(rs)
                    if rs.rect.height() > 200.0
                        && rs.rect.width() > 140.0
                        && rs.rect.width() < 270.0
                        && rs.fill == Color32::from_rgb(0x16, 0x1C, 0x29) =>
                {
                    Some(rs.rect)
                }
                _ => None,
            })
            .collect();
        // 5 shelf cards + 5 trending grid cards = 10 total poster rects
        assert_eq!(
            card_rects.len(),
            10,
            "expected 5 visible rec cards + 5 visible trending cards (only Completed hidden), got {}",
            card_rects.len()
        );

        // Search mode (`active_query` non-empty) keeps Completed items visible with status pill badges
        let mut search_out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 1400.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let _ = render_discover_view(
                        ui,
                        DiscoverViewState {
                            category: MediaCategory::All,
                            selected_genre: MediaGenre::All,
                            active_query: "Hero",
                            items: &items,
                            watching_entries: &[],
                            recommendation_shelves: &shelves,
                            hero_index: &mut hero_index,
                            hovered_card_id: &mut hovered_card_id,
                            page: 1,
                            total_pages: 1,
                            is_loading: false,
                            is_loading_more: false,
                            error_message: None,
                            library_statuses: &statuses,
                            resolved_hero_backdrops: &HashMap::new(),
                        },
                        &mut cache,
                        &rt,
                        &tx,
                    );
                });
            },
        );
        let search_texts = collect_texts(&search_out.shapes);
        search_out.textures_delta.clear();
        assert!(search_texts.iter().any(|t| t.contains("Search: \"Hero\"")));
        assert!(search_texts.iter().any(|t| t == "Completed"));
        assert!(search_texts.iter().any(|t| t == "Watching"));
        assert!(search_texts.iter().any(|t| t == "Watch Later"));
        assert!(search_texts.iter().any(|t| t == "On Hold"));
        assert!(search_texts.iter().any(|t| t == "Dropped"));
        assert!(!search_texts
            .iter()
            .any(|t| t == "Because You're Watching Anchor Film"));

        let _ = std::fs::remove_dir_all(&cache_dir);
    }

    #[test]
    fn continue_watching_cards_use_portrait_poster_uvs_and_clean_bounds() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let cache_dir = std::env::temp_dir().join(format!(
            "cinevault_cw_portrait_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&cache_dir);
        let mut cache = ImageCache::new(cache_dir.clone()).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();

        let mut series = sample_item(
            "tt7770001",
            "tv",
            true,
            "My Instant Death Ability Is Overpowered and Very Long Title",
        );
        series.total_episodes = 12;
        let mut entry = series.to_library_entry(WatchStatus::Watching);
        entry.current_season = 1;
        entry.current_episode = 4;

        let mut out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 400.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let _ = render_continue_watching_row(ui, &[&entry], &mut cache, &rt, &tx);
                });
            },
        );
        let shapes = std::mem::take(&mut out.shapes);
        out.textures_delta.clear();

        fn walk_shapes(
            shape: &Shape,
            card_rects: &mut Vec<Rect>,
            thumb_rects: &mut Vec<Rect>,
            text_rects: &mut Vec<(String, Rect)>,
            plus_ep_rect: &mut Option<Rect>,
        ) {
            match shape {
                Shape::Vec(children) => {
                    for ch in children {
                        walk_shapes(ch, card_rects, thumb_rects, text_rects, plus_ep_rect);
                    }
                }
                Shape::Rect(rs) => {
                    let sz = rs.rect.size();
                    if (sz.x - 272.0).abs() < 1.0 && (sz.y - 84.0).abs() < 1.0 {
                        card_rects.push(rs.rect);
                    } else if (sz.x - 44.0).abs() < 1.0 && (sz.y - 66.0).abs() < 1.0 {
                        thumb_rects.push(rs.rect);
                    }
                }
                Shape::Text(ts) if !ts.galley.text().is_empty() => {
                    let r = Rect::from_min_size(ts.pos, ts.galley.size());
                    if ts.galley.text() == "+1 Ep" {
                        *plus_ep_rect = Some(Rect::from_center_size(r.center(), vec2(40.0, 40.0)));
                    } else if ts.galley.text() != "Continue Watching" {
                        text_rects.push((ts.galley.text().to_string(), r));
                    }
                }
                _ => {}
            }
        }

        let mut card_rects = Vec::new();
        let mut thumb_rects = Vec::new();
        let mut text_rects = Vec::new();
        let mut plus_ep_rect = None;
        for cs in &shapes {
            walk_shapes(
                &cs.shape,
                &mut card_rects,
                &mut thumb_rects,
                &mut text_rects,
                &mut plus_ep_rect,
            );
        }

        assert!(!card_rects.is_empty());
        assert!(!thumb_rects.is_empty());
        let card_rect = card_rects[0];
        let thumb_rect = thumb_rects[0];
        let plus_rect = plus_ep_rect.expect("missing +1 Ep button");

        assert!(
            ((thumb_rect.width() / thumb_rect.height()) - (2.0 / 3.0)).abs() < 0.02,
            "expected 2:3 portrait thumbnail, got {:?}",
            thumb_rect.size()
        );
        assert!(card_rect.contains_rect(thumb_rect));
        let top_pad = thumb_rect.top() - card_rect.top();
        let bot_pad = card_rect.bottom() - thumb_rect.bottom();
        assert!((top_pad - bot_pad).abs() < 1.0);

        for (txt, r) in &text_rects {
            assert!(
                r.left() >= thumb_rect.right() + 10.0,
                "text '{txt}' overlaps thumbnail: {r:?} vs {thumb_rect:?}"
            );
            assert!(
                r.right() <= plus_rect.left() + 1.0,
                "text '{txt}' overlaps +1 Ep button: {r:?} vs {plus_rect:?}"
            );
            assert!(
                r.top() >= card_rect.top() && r.bottom() <= card_rect.bottom(),
                "text '{txt}' outside card vertically: {r:?} vs {card_rect:?}"
            );
        }

        // Verify cover_uv_rect behavior for 2:3 portrait vs 16:9 landscape textures
        let portrait_tex = ctx.load_texture(
            "cw_test_portrait",
            egui::ColorImage::filled([200, 300], Color32::WHITE),
            egui::TextureOptions::LINEAR,
        );
        let uv_portrait =
            crate::ui::details_modal::cover_uv_rect(&ctx, portrait_tex.id(), thumb_rect);
        assert!((uv_portrait.width() - 1.0).abs() < 0.01);
        assert!((uv_portrait.height() - 1.0).abs() < 0.01);

        let landscape_tex = ctx.load_texture(
            "cw_test_landscape",
            egui::ColorImage::filled([160, 90], Color32::WHITE),
            egui::TextureOptions::LINEAR,
        );
        let uv_landscape =
            crate::ui::details_modal::cover_uv_rect(&ctx, landscape_tex.id(), thumb_rect);
        assert!(uv_landscape.width() < 0.99);
        assert!((uv_landscape.height() - 1.0).abs() < 0.01);

        let _ = std::fs::remove_dir_all(&cache_dir);
    }

    #[test]
    fn continue_watching_movie_renders_completed_check_button_and_series_keeps_plus_one_ep() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let cache_dir = std::env::temp_dir().join(format!(
            "cinevault_cw_movie_complete_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&cache_dir);
        let mut cache = ImageCache::new(cache_dir.clone()).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();

        let movie = sample_item("tt8880001", "movie", false, "Dune: Part Two");
        let movie_entry = movie.to_library_entry(WatchStatus::Watching);

        let mut series = sample_item("tt8880002", "tv", false, "The Mentalist");
        series.total_episodes = 23;
        let mut series_entry = series.to_library_entry(WatchStatus::Watching);
        series_entry.current_season = 1;
        series_entry.current_episode = 4;

        let mut render = |events: Vec<egui::Event>| {
            let mut act = None;
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 400.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        act = render_continue_watching_row(
                            ui,
                            &[&movie_entry, &series_entry],
                            &mut cache,
                            &rt,
                            &tx,
                        );
                    });
                },
            );
            let shapes = std::mem::take(&mut out.shapes);
            out.textures_delta.clear();
            (shapes, act)
        };

        let (shapes, _) = render(vec![]);

        fn collect_cards_and_texts(
            shape: &Shape,
            card_rects: &mut Vec<Rect>,
            plus_ep_rects: &mut Vec<Rect>,
        ) {
            match shape {
                Shape::Vec(children) => {
                    for ch in children {
                        collect_cards_and_texts(ch, card_rects, plus_ep_rects);
                    }
                }
                Shape::Rect(rs) => {
                    let sz = rs.rect.size();
                    if (sz.x - 272.0).abs() < 1.0 && (sz.y - 84.0).abs() < 1.0 {
                        card_rects.push(rs.rect);
                    }
                }
                Shape::Text(ts) if ts.galley.text() == "+1 Ep" => {
                    let r = Rect::from_min_size(ts.pos, ts.galley.size());
                    plus_ep_rects.push(Rect::from_center_size(r.center(), vec2(40.0, 40.0)));
                }
                _ => {}
            }
        }

        let mut card_rects = Vec::new();
        let mut plus_ep_rects = Vec::new();
        for cs in &shapes {
            collect_cards_and_texts(&cs.shape, &mut card_rects, &mut plus_ep_rects);
        }
        assert!(card_rects.len() >= 2);
        let movie_card = card_rects[0];
        let series_card = card_rects[1];

        // Only the series card renders "+1 Ep"; the movie card does not
        assert_eq!(plus_ep_rects.len(), 1);
        assert!(series_card.contains_rect(plus_ep_rects[0]));
        assert!(!movie_card.contains_rect(plus_ep_rects[0]));

        let movie_btn_center = Pos2::new(movie_card.right() - 32.0, movie_card.center().y);
        render(vec![egui::Event::PointerMoved(movie_btn_center)]);
        render(vec![
            egui::Event::PointerMoved(movie_btn_center),
            egui::Event::PointerButton {
                pos: movie_btn_center,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        let (_, movie_act) = render(vec![
            egui::Event::PointerMoved(movie_btn_center),
            egui::Event::PointerButton {
                pos: movie_btn_center,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        assert!(matches!(
            movie_act,
            Some(DiscoverUiAction::SetStatus(ref it, WatchStatus::Completed))
                if it.imdb_id == "tt8880001"
        ));

        let series_btn_center = Pos2::new(series_card.right() - 32.0, series_card.center().y);
        render(vec![egui::Event::PointerMoved(series_btn_center)]);
        render(vec![
            egui::Event::PointerMoved(series_btn_center),
            egui::Event::PointerButton {
                pos: series_btn_center,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        let (_, series_act) = render(vec![
            egui::Event::PointerMoved(series_btn_center),
            egui::Event::PointerButton {
                pos: series_btn_center,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        assert!(matches!(
            series_act,
            Some(DiscoverUiAction::IncrementEpisode { ref imdb_id, .. })
                if imdb_id == "tt8880002"
        ));

        let _ = std::fs::remove_dir_all(&cache_dir);
    }
}
