use crate::db::LibraryStatusIndex;
use crate::image_cache::ImageCache;
use crate::models::{
    format_timestamp, AppEvent, LibraryEntry, MediaCategory, MediaGenre, MediaItem, WatchStatus,
};
use crate::ui::poster_card::{
    discover_grid_layout, draw_discover_poster_card, render_add_status_menu_popup,
    PosterCardAction, TRENDING_SPACING,
};
use crate::ui::theme;
use egui::{
    vec2, Align, Color32, CornerRadius, CursorIcon, Layout, Margin, Pos2, Rect, RichText,
    ScrollArea, Sense, Shape, Stroke, StrokeKind,
};
use std::sync::mpsc;

const HERO_HEIGHT: f32 = 356.0;
const HERO_SIDE_PAD: f32 = 36.0;
const HERO_CONTENT_TOP: f32 = 116.0;
const HERO_CONTENT_MAX_W: f32 = 450.0;
const SECTION_SIDE_PAD: f32 = 36.0;
const TOP_BAR_CLEARANCE: f32 = 76.0;

pub enum DiscoverUiAction {
    Refresh,
    LoadMore,
    ClearGenre,
    OpenSettings,
    SwitchToLibrary,
    OpenDetails(MediaItem),
    SetStatus(MediaItem, WatchStatus),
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
    pub hero_index: &'a mut usize,
    pub hovered_card_id: &'a mut Option<String>,
    pub page: u32,
    pub total_pages: u32,
    pub is_loading: bool,
    pub is_loading_more: bool,
    pub error_message: Option<&'a str>,
    pub library_statuses: &'a LibraryStatusIndex,
}

pub fn render_discover_view(
    ui: &mut egui::Ui,
    state: DiscoverViewState<'_>,
    image_cache: &mut ImageCache,
    runtime: &tokio::runtime::Runtime,
    tx: &mpsc::Sender<AppEvent>,
) -> Option<DiscoverUiAction> {
    let mut action: Option<DiscoverUiAction> = None;

    let visible_items: Vec<&MediaItem> = state
        .items
        .iter()
        .filter(|item| !state.library_statuses.is_completed(item))
        .collect();

    let is_searching = !state.active_query.trim().is_empty();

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

            // 1. Seamless Full-Bleed Hero Banner (Browse mode only; collapsed during active search)
            let show_hero = !is_searching && !visible_items.is_empty();
            if show_hero {
                let hero_count = visible_items.len().min(5);
                if *state.hero_index >= hero_count {
                    *state.hero_index = 0;
                }
                let hero_item = visible_items[*state.hero_index];
                let saved_status = state.library_statuses.get_for_item(hero_item);

                if let Some(hero_act) = render_full_bleed_hero(
                    ui,
                    hero_item,
                    *state.hero_index,
                    hero_count,
                    saved_status,
                    state.hero_index,
                    image_cache,
                    runtime,
                    tx,
                ) {
                    action = Some(hero_act);
                }
            } else {
                ui.add_space(TOP_BAR_CLEARANCE);
            }

            // 2. Shelves & Grid Container (36.0px side margins)
            egui::Frame::new()
                .fill(Color32::TRANSPARENT)
                .inner_margin(Margin {
                    left: SECTION_SIDE_PAD as i8,
                    right: SECTION_SIDE_PAD as i8,
                    top: if show_hero { 0 } else { 10 },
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
                            ui.add_space(18.0);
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

                    // 2c. 6-Column "Trending This Week" Grid (14.0px gap) + floating right-edge chevron
                    let grid_w = ui.available_width();
                    let (cols, card_w, use_strip) = discover_grid_layout(grid_w);
                    let mut first_row_rect: Option<Rect> = None;

                    if use_strip {
                        let strip_resp = ScrollArea::horizontal()
                            .id_salt("trending_narrow_strip")
                            .vscroll(false)
                            .show(ui, |ui| {
                                ui.horizontal_top(|ui| {
                                    ui.spacing_mut().item_spacing =
                                        vec2(TRENDING_SPACING, TRENDING_SPACING);
                                    for &item in &visible_items {
                                        let saved_status =
                                            state.library_statuses.get_for_item(item);
                                        let salt = format!("disc_{}", item.unique_key());
                                        if let Some(card_act) = draw_discover_poster_card(
                                            ui,
                                            &salt,
                                            card_w,
                                            item,
                                            saved_status,
                                            state.hovered_card_id,
                                            image_cache,
                                            runtime,
                                            tx,
                                        ) {
                                            map_card_action(item, card_act, &mut action);
                                        }
                                    }
                                });
                            });
                        first_row_rect = Some(strip_resp.inner_rect);
                    } else {
                        ui.scope(|ui| {
                            ui.spacing_mut().item_spacing =
                                vec2(TRENDING_SPACING, TRENDING_SPACING);
                            for (row_idx, chunk) in visible_items.chunks(cols).enumerate() {
                                let row_resp = ui.horizontal_top(|ui| {
                                    for &item in chunk {
                                        let saved_status =
                                            state.library_statuses.get_for_item(item);
                                        let salt = format!("disc_{}", item.unique_key());
                                        if let Some(card_act) = draw_discover_poster_card(
                                            ui,
                                            &salt,
                                            card_w,
                                            item,
                                            saved_status,
                                            state.hovered_card_id,
                                            image_cache,
                                            runtime,
                                            tx,
                                        ) {
                                            map_card_action(item, card_act, &mut action);
                                        }
                                    }
                                });
                                if row_idx == 0 {
                                    first_row_rect = Some(row_resp.response.rect);
                                }
                            }
                        });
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
        PosterCardAction::IncrementEpisode | PosterCardAction::RemoveFromLibrary => {}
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

#[allow(clippy::too_many_arguments)]
fn render_full_bleed_hero(
    ui: &mut egui::Ui,
    item: &MediaItem,
    hero_idx: usize,
    hero_count: usize,
    saved_status: Option<WatchStatus>,
    hero_index_mut: &mut usize,
    image_cache: &mut ImageCache,
    runtime: &tokio::runtime::Runtime,
    tx: &mpsc::Sender<AppEvent>,
) -> Option<DiscoverUiAction> {
    let mut action: Option<DiscoverUiAction> = None;
    let ctx = ui.ctx().clone();
    let hero_w = ui.available_width().max(320.0);

    let (hero_rect, hero_resp) = ui.allocate_exact_size(vec2(hero_w, HERO_HEIGHT), Sense::hover());

    // Base fill matching #0B0E14 (zero borders, zero divider lines)
    ui.painter()
        .rect_filled(hero_rect, CornerRadius::ZERO, theme::BG_WINDOW);

    // Right-biased widescreen artwork
    let banner_path = if !item.backdrop_path.trim().is_empty() {
        item.backdrop_path.trim()
    } else {
        item.poster_path.trim()
    };

    if !banner_path.is_empty() {
        let banner_tid = image_cache
            .get_or_request(&ctx, "banner", banner_path, runtime, tx)
            .or_else(|| {
                image_cache
                    .get_or_request(&ctx, "w780", banner_path, runtime, tx)
                    .or_else(|| image_cache.get_cached("w500", banner_path))
                    .or_else(|| image_cache.get_or_request(&ctx, "w342", banner_path, runtime, tx))
            });

        if let Some(tid) = banner_tid {
            let tex_size = ctx
                .tex_manager()
                .read()
                .meta(tid)
                .filter(|m| m.resolution[0] > 0 && m.resolution[1] > 0)
                .map(|m| vec2(m.resolution[0] as f32, m.resolution[1] as f32))
                .unwrap_or_else(|| vec2(1280.0, 720.0));

            let art_rect = if tex_size.y >= tex_size.x {
                Rect::from_min_max(
                    Pos2::new(hero_rect.left() + hero_rect.width() * 0.34, hero_rect.top()),
                    hero_rect.max,
                )
            } else {
                Rect::from_min_max(
                    Pos2::new(hero_rect.left() + hero_rect.width() * 0.16, hero_rect.top()),
                    hero_rect.max,
                )
            };

            let uv = compute_right_anchored_cover_uv(tex_size, art_rect, 0.68, 0.24);
            ui.painter().add(Shape::Rect(
                egui::epaint::RectShape::filled(art_rect, CornerRadius::ZERO, Color32::WHITE)
                    .with_texture(tid, uv),
            ));
        }
    }

    // Seamless Multi-Directional Gradient Dissolve into #0B0E14
    ui.painter().add(build_left_gradient_mesh(hero_rect));
    ui.painter().add(build_bottom_gradient_mesh(hero_rect));
    ui.painter().add(build_top_vignette_mesh(hero_rect));

    // Left Content Column (left: 36.0px, top: 116.0px, max_width: 450.0px)
    let content_w = HERO_CONTENT_MAX_W.min((hero_rect.width() - HERO_SIDE_PAD * 2.0).max(240.0));
    let content_rect = Rect::from_min_max(
        Pos2::new(hero_rect.left() + HERO_SIDE_PAD, hero_rect.top() + HERO_CONTENT_TOP),
        Pos2::new(
            hero_rect.left() + HERO_SIDE_PAD + content_w,
            hero_rect.bottom() - 10.0,
        ),
    );

    if content_rect.width() > 160.0 && content_rect.height() > 90.0 {
        let mut content_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(content_rect)
                .layout(Layout::top_down(Align::LEFT)),
        );
        content_ui.set_clip_rect(content_rect.intersect(ui.clip_rect()));
        content_ui.spacing_mut().item_spacing = vec2(6.0, 0.0);

        // 1. Eyebrow Metadata (11.5px bold, 6.0px bottom gap)
        content_ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 2.0);
            let cat_upper = match item.badge_category() {
                MediaCategory::Movies => "MOVIE",
                MediaCategory::WebSeries => "WEB SERIES",
                MediaCategory::Anime => "ANIME",
                MediaCategory::All => "FEATURED",
            };
            let mut prefix_parts = vec![format!("#{} TRENDING", hero_idx + 1), cat_upper.to_string()];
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
        content_ui.add_space(6.0);

        // 2. Hero Title (34.0px bold #FFFFFF, 8.0px bottom gap)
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
        content_ui.add_space(8.0);

        // 3. Real Synopsis (13.5px #E2E8F0, max 2 wrapped lines with ellipsis, 20.0px bottom gap)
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
                        .color(theme::TEXT_HERO_SYNOPSIS),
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
        content_ui.add_space(20.0);

        // 4. Hero Action Buttons (12.0px gap, height 38.0px, full capsule CornerRadius 19)
        content_ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = vec2(12.0, 0.0);
            ui.spacing_mut().button_padding = vec2(20.0, 8.0);

            let details_btn = egui::Button::new(
                RichText::new("▶  View Details")
                    .size(13.5)
                    .strong()
                    .color(Color32::WHITE),
            )
            .fill(theme::PRIMARY)
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(19))
            .min_size(vec2(0.0, 38.0));

            let details_resp = ui
                .add(details_btn)
                .on_hover_cursor(CursorIcon::PointingHand);
            if details_resp.hovered() {
                ui.painter().rect_filled(
                    details_resp.rect,
                    CornerRadius::same(19),
                    Color32::from_rgba_unmultiplied(0x4F, 0x46, 0xE5, 55),
                );
            }
            if details_resp.clicked() {
                action = Some(DiscoverUiAction::OpenDetails(item.clone()));
            }

            if let Some(status) = saved_status {
                let (pill_bg, pill_border, pill_fg) = theme::status_pill_colors(status);
                egui::Frame::new()
                    .fill(pill_bg)
                    .stroke(Stroke::new(1.0, pill_border))
                    .corner_radius(CornerRadius::same(19))
                    .inner_margin(Margin::symmetric(20, 9))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(format!("✓ {}", status.as_str()))
                                .size(13.5)
                                .strong()
                                .color(pill_fg),
                        );
                    });
            } else {
                let hero_menu_state_id = egui::Id::unique("hero_add_status_menu_open");
                let hero_item_key = item.unique_key();
                let mut open_hero_menu = ui
                    .ctx()
                    .data(|d| d.get_temp::<Option<String>>(hero_menu_state_id).unwrap_or(None));
                let hero_menu_open = open_hero_menu.as_deref() == Some(hero_item_key.as_str());

                let add_btn = egui::Button::new(
                    RichText::new("+ Add to Library")
                        .size(13.5)
                        .color(Color32::from_rgb(0xF1, 0xF5, 0xF9)),
                )
                .fill(theme::HERO_SECONDARY_FILL)
                .stroke(Stroke::new(
                    1.0,
                    if hero_menu_open {
                        theme::BORDER_HOVER
                    } else {
                        theme::HERO_SECONDARY_STROKE
                    },
                ))
                .corner_radius(CornerRadius::same(19))
                .min_size(vec2(0.0, 38.0));

                let add_resp = ui
                    .add(add_btn)
                    .on_hover_cursor(CursorIcon::PointingHand);
                if add_resp.hovered() || hero_menu_open {
                    ui.painter().rect_filled(
                        add_resp.rect,
                        CornerRadius::same(19),
                        Color32::from_rgba_unmultiplied(255, 255, 255, 18),
                    );
                }
                if add_resp.clicked() {
                    if hero_menu_open {
                        open_hero_menu = None;
                    } else {
                        open_hero_menu = Some(hero_item_key.clone());
                    }
                }

                if let Some(chosen_status) = render_add_status_menu_popup(
                    ui.ctx(),
                    "hero_add_status_popup",
                    add_resp.rect,
                    &mut open_hero_menu,
                    &hero_item_key,
                ) {
                    action = Some(DiscoverUiAction::SetStatus(item.clone(), chosen_status));
                }
                ui.ctx()
                    .data_mut(|d| d.insert_temp(hero_menu_state_id, open_hero_menu));
            }
        });
    }

    // Hover-only subtle ‹ / › arrows (NO bottom-right dot strip)
    if hero_count > 1 {
        let hero_hovered = hero_resp.hovered() || ui.rect_contains_pointer(hero_rect);
        if hero_hovered {
            let nav_rect = Rect::from_min_max(
                Pos2::new(hero_rect.right() - 106.0, hero_rect.bottom() - 56.0),
                Pos2::new(hero_rect.right() - SECTION_SIDE_PAD, hero_rect.bottom() - 22.0),
            );
            let mut nav_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(nav_rect)
                    .layout(Layout::right_to_left(Align::Center)),
            );
            nav_ui.spacing_mut().item_spacing = vec2(8.0, 0.0);

            let next_btn = egui::Button::new(
                RichText::new("›").size(16.0).strong().color(Color32::WHITE),
            )
            .fill(theme::HERO_SECONDARY_FILL)
            .stroke(Stroke::new(1.0, theme::FROST_GLASS_STROKE))
            .corner_radius(CornerRadius::same(14))
            .min_size(vec2(28.0, 28.0));
            if nav_ui
                .add(next_btn)
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                *hero_index_mut = (hero_idx + 1) % hero_count;
            }

            let prev_btn = egui::Button::new(
                RichText::new("‹").size(16.0).strong().color(Color32::WHITE),
            )
            .fill(theme::HERO_SECONDARY_FILL)
            .stroke(Stroke::new(1.0, theme::FROST_GLASS_STROKE))
            .corner_radius(CornerRadius::same(14))
            .min_size(vec2(28.0, 28.0));
            if nav_ui
                .add(prev_btn)
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                *hero_index_mut = (hero_idx + hero_count - 1) % hero_count;
            }
        }
    }

    action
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

    ScrollArea::horizontal()
        .id_salt("continue_watching_scroll")
        .vscroll(false)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = vec2(14.0, 0.0);

                for &entry in entries {
                    let card_w = 264.0;
                    let card_h = 78.0;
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

                    // Left Thumbnail (74x54, radius 8) inside 12px card padding
                    let thumb_rect = Rect::from_min_size(
                        Pos2::new(card_rect.left() + 12.0, card_rect.center().y - 27.0),
                        vec2(74.0, 54.0),
                    );
                    let art_path = if !entry.backdrop_path.trim().is_empty() {
                        entry.backdrop_path.as_str()
                    } else {
                        entry.poster_path.as_str()
                    };
                    let thumb_tid = image_cache
                        .get_cached("w342", art_path)
                        .or_else(|| {
                            image_cache.get_or_request(
                                ui.ctx(),
                                "w185",
                                art_path,
                                runtime,
                                tx,
                            )
                        });
                    if let Some(tid) = thumb_tid {
                        egui::Image::new((tid, thumb_rect.size()))
                            .corner_radius(CornerRadius::same(8))
                            .paint_at(ui, thumb_rect);
                    } else {
                        ui.painter().rect_filled(
                            thumb_rect,
                            CornerRadius::same(8),
                            Color32::from_rgb(0x21, 0x28, 0x36),
                        );
                    }

                    // Right Circular +1 Ep Button (40x40 circle) for episodic titles
                    let mut plus_clicked = false;
                    let right_reserve = if entry.is_episodic() { 58.0 } else { 12.0 };
                    if entry.is_episodic() {
                        let at_cap = entry.total_episodes > 0
                            && entry.current_episode >= entry.total_episodes;
                        let btn_rect = Rect::from_min_size(
                            Pos2::new(card_rect.right() - 52.0, card_rect.center().y - 20.0),
                            vec2(40.0, 40.0),
                        );
                        let mut btn_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(btn_rect)
                                .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
                        );
                        let btn_resp = btn_ui.allocate_rect(btn_rect, Sense::click());
                        let circle_fill = if at_cap {
                            Color32::from_rgb(0x1E, 0x24, 0x30)
                        } else if btn_resp.hovered() {
                            Color32::from_rgb(0x35, 0x3F, 0x54)
                        } else {
                            Color32::from_rgb(0x26, 0x2D, 0x3B)
                        };
                        btn_ui.painter().circle(
                            btn_rect.center(),
                            20.0,
                            circle_fill,
                            Stroke::new(1.0, Color32::from_rgb(0x38, 0x42, 0x54)),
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

                        if !at_cap && btn_resp.hovered() {
                            btn_ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        if !at_cap && btn_resp.clicked() {
                            plus_clicked = true;
                            action = Some(DiscoverUiAction::IncrementEpisode {
                                imdb_id: entry.imdb_id.clone(),
                                tmdb_id: entry.tmdb_id,
                                media_type: entry.media_type.clone(),
                            });
                        }
                    }

                    // Middle Column
                    let info_rect = Rect::from_min_max(
                        Pos2::new(thumb_rect.right() + 10.0, card_rect.top() + 10.0),
                        Pos2::new(card_rect.right() - right_reserve, card_rect.bottom() - 10.0),
                    );
                    let mut info_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(info_rect)
                            .layout(Layout::top_down(Align::LEFT)),
                    );
                    info_ui.set_clip_rect(info_rect.intersect(ui.clip_rect()));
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

                    // Subtitle row (+ percentage right-aligned above progress bar edge)
                    info_ui.horizontal(|ui| {
                        ui.set_width(info_rect.width());
                        let sub_text = if entry.is_episodic() {
                            format!(
                                "S{} • Ep {}",
                                entry.current_season.max(1),
                                entry.current_episode
                            )
                        } else {
                            entry.badge_category().label().to_string()
                        };
                        ui.label(
                            RichText::new(sub_text)
                                .size(11.5)
                                .color(theme::TEXT_MUTED),
                        );

                        if entry.paused_at_seconds <= 0
                            && entry.is_episodic()
                            && entry.total_episodes > 0
                            && let Some(frac) = frac_opt
                        {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(
                                    RichText::new(format!("{:.0}%", frac * 100.0))
                                        .size(11.0)
                                        .color(theme::TEXT_MUTED),
                                );
                            });
                        }
                    });

                    info_ui.add_space(3.0);

                    // Bottom Progress Indicator
                    if entry.paused_at_seconds > 0 {
                        let paused_text =
                            format!("⏱ Paused {}", format_timestamp(entry.paused_at_seconds));
                        egui::Frame::new()
                            .fill(theme::PAUSED_BG)
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::symmetric(8, 2))
                            .show(&mut info_ui, |ui| {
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

                    if card_resp.hovered() && !plus_clicked {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                    if card_resp.clicked() && !plus_clicked {
                        action = Some(DiscoverUiAction::OpenDetails(entry.to_media_item()));
                    }
                }
            });
        });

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
                            .color(Color32::WHITE),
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

fn compute_right_anchored_cover_uv(
    tex_size: egui::Vec2,
    target_rect: Rect,
    focal_x: f32,
    focal_y: f32,
) -> Rect {
    if tex_size.x <= 0.0 || tex_size.y <= 0.0 {
        return Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    }
    let tex_aspect = tex_size.x / tex_size.y.max(1.0);
    let rect_aspect = target_rect.width() / target_rect.height().max(1.0);
    if tex_aspect < rect_aspect {
        let uv_h = (tex_aspect / rect_aspect).clamp(0.18, 1.0);
        let uv_top = ((1.0 - uv_h) * focal_y).clamp(0.0, 1.0 - uv_h);
        let uv_bottom = (uv_top + uv_h).clamp(0.0, 1.0);
        Rect::from_min_max(Pos2::new(0.0, uv_top), Pos2::new(1.0, uv_bottom))
    } else {
        let uv_w = (rect_aspect / tex_aspect).clamp(0.18, 1.0);
        let uv_left = ((1.0 - uv_w) * focal_x).clamp(0.0, 1.0 - uv_w);
        let uv_right = (uv_left + uv_w).clamp(0.0, 1.0);
        Rect::from_min_max(Pos2::new(uv_left, 0.0), Pos2::new(uv_right, 1.0))
    }
}

fn window_bg_alpha(alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(
        theme::BG_WINDOW.r(),
        theme::BG_WINDOW.g(),
        theme::BG_WINDOW.b(),
        alpha,
    )
}

fn build_left_gradient_mesh(rect: Rect) -> Shape {
    let w = rect.width().max(1.0);
    // Horizontal mesh scrim from #0B0E14 (alpha 255) across 0%..38% fading to alpha 0 across 38%..74%
    let stops: [(f32, u8); 4] = [(0.00, 255), (0.38, 255), (0.74, 0), (1.00, 0)];
    let mut mesh = egui::epaint::Mesh::default();
    for (idx, &(frac, alpha)) in stops.iter().enumerate() {
        let x = rect.left() + w * frac;
        let col = window_bg_alpha(alpha);
        mesh.colored_vertex(Pos2::new(x, rect.top()), col);
        mesh.colored_vertex(Pos2::new(x, rect.bottom()), col);
        if idx > 0 {
            let base = ((idx - 1) * 2) as u32;
            mesh.add_triangle(base, base + 1, base + 2);
            mesh.add_triangle(base + 1, base + 3, base + 2);
        }
    }
    Shape::mesh(mesh)
}

fn build_bottom_gradient_mesh(rect: Rect) -> Shape {
    let fade_h = 96.0_f32.min(rect.height());
    let start_y = rect.bottom() - fade_h;
    let stops: [(f32, u8); 3] = [(0.0, 0), (0.55, 165), (1.0, 255)];
    let mut mesh = egui::epaint::Mesh::default();
    for (idx, &(frac, alpha)) in stops.iter().enumerate() {
        let y = start_y + fade_h * frac;
        let col = window_bg_alpha(alpha);
        mesh.colored_vertex(Pos2::new(rect.left(), y), col);
        mesh.colored_vertex(Pos2::new(rect.right(), y), col);
        if idx > 0 {
            let base = ((idx - 1) * 2) as u32;
            mesh.add_triangle(base, base + 1, base + 2);
            mesh.add_triangle(base + 1, base + 3, base + 2);
        }
    }
    Shape::mesh(mesh)
}

fn build_top_vignette_mesh(rect: Rect) -> Shape {
    let top_h = 72.0_f32.min(rect.height() * 0.25);
    let stops: [(f32, u8); 3] = [(0.0, 90), (0.55, 42), (1.0, 0)];
    let mut mesh = egui::epaint::Mesh::default();
    for (idx, &(frac, alpha)) in stops.iter().enumerate() {
        let y = rect.top() + top_h * frac;
        let col = window_bg_alpha(alpha);
        mesh.colored_vertex(Pos2::new(rect.left(), y), col);
        mesh.colored_vertex(Pos2::new(rect.right(), y), col);
        if idx > 0 {
            let base = ((idx - 1) * 2) as u32;
            mesh.add_triangle(base, base + 1, base + 2);
            mesh.add_triangle(base + 1, base + 3, base + 2);
        }
    }
    Shape::mesh(mesh)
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
            .insert("tt1000006".to_string(), WatchStatus::PlanToWatch);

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
                                hero_index: &mut hero_index,
                                hovered_card_id: &mut hovered_card_id,
                                page: 1,
                                total_pages: 2,
                                is_loading: false,
                                is_loading_more: false,
                                error_message: None,
                                library_statuses: &statuses,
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
        // Hero Banner shows first non-completed item ("Dune: Part Two")
        assert!(rendered_texts.iter().any(|t| t == "Dune: Part Two"));
        assert!(rendered_texts.iter().any(|t| t.contains("#1 TRENDING")));
        assert!(rendered_texts.iter().any(|t| t == "▶  View Details"));
        assert!(rendered_texts.iter().any(|t| t == "✓ Watching"));
        // No Refresh button on Trending This Week header
        assert!(!rendered_texts.iter().any(|t| t.contains("Refresh")));
        // Trending grid items visible
        assert!(rendered_texts.iter().any(|t| t == "Unwatched Series"));
        assert!(rendered_texts.iter().any(|t| t == "Plan Anime"));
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
                                hero_index: &mut hero_index,
                                hovered_card_id: &mut hovered_card_id,
                                page: 1,
                                total_pages: 1,
                                is_loading: false,
                                is_loading_more: false,
                                error_message: None,
                                library_statuses: &statuses,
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
                                hero_index: &mut hero_index,
                                hovered_card_id: &mut hovered_card_id,
                                page: 1,
                                total_pages: 1,
                                is_loading: false,
                                is_loading_more: false,
                                error_message: None,
                                library_statuses: &statuses,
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
                        let r = ts.visual_bounding_rect();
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
                                    hero_index: &mut hero_index,
                                    hovered_card_id: &mut hovered_card_id,
                                    page: 1,
                                    total_pages: 1,
                                    is_loading: false,
                                    is_loading_more: false,
                                    error_message: None,
                                    library_statuses: &statuses,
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

        let (shapes, _) = render_once(vec![]);
        let add_pos = collect_rects(&shapes)
            .into_iter()
            .find(|(t, _)| t == "+ Add to Library")
            .expect("missing Hero + Add to Library")
            .1
            .center();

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
}
