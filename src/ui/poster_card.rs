use crate::image_cache::ImageCache;
use crate::models::{
    format_timestamp, AppEvent, LibraryEntry, MediaItem, WatchPriority, WatchStatus,
};
use crate::ui::theme;
use egui::{
    vec2, Align, Color32, CornerRadius, CursorIcon, Layout, Margin, Pos2, Rect, RichText, Sense,
    Stroke, StrokeKind,
};
use std::sync::mpsc;

pub const CARD_WIDTH: f32 = 212.0;
pub const CARD_PADDING: f32 = 10.0;
pub const INNER_WIDTH: f32 = 192.0;
pub const POSTER_WIDTH: f32 = 192.0;
pub const POSTER_HEIGHT: f32 = 272.0;
pub const SPACING: f32 = 16.0;
pub const TRENDING_SPACING: f32 = 14.0;
pub const TITLE_HEIGHT: f32 = 36.0;
pub const DISCOVER_CARD_RADIUS: u8 = 12;
pub const DISCOVER_NARROW_BREAKPOINT: f32 = 900.0;

pub fn grid_columns(available_width: f32) -> usize {
    let available = (available_width - 32.0).max(CARD_WIDTH);
    ((available + SPACING) / (CARD_WIDTH + SPACING))
        .floor()
        .max(1.0) as usize
}

/// Computes `(columns, card_width, use_horizontal_strip)` for the Trending / Discover grid.
/// Uses a responsive 6-column layout with `14.0` px spacing on standard viewports and switches
/// to a horizontal strip on narrow windows so poster cards never become cramped.
pub fn discover_grid_layout(available_width: f32) -> (usize, f32, bool) {
    if available_width < DISCOVER_NARROW_BREAKPOINT {
        return (1, 174.0, true);
    }
    let cols = 6usize;
    let total_gaps = (cols - 1) as f32 * TRENDING_SPACING;
    let card_w = ((available_width - total_gaps) / cols as f32).clamp(142.0, 260.0);
    (cols, card_w, false)
}

pub enum PosterCardMode<'a> {
    #[allow(dead_code)]
    Discover {
        item: &'a MediaItem,
        saved_status: Option<WatchStatus>,
    },
    Library {
        entry: &'a LibraryEntry,
    },
}

pub enum PosterCardAction {
    OpenDetails,
    SetStatus(WatchStatus),
    SetWatchPriority(WatchPriority),
    IncrementEpisode,
    RemoveFromLibrary,
}

fn paint_poster_artwork(
    ui: &mut egui::Ui,
    poster_rect: Rect,
    poster_path: &str,
    corner_radius: CornerRadius,
    image_cache: &mut ImageCache,
    runtime: &tokio::runtime::Runtime,
    tx: &mpsc::Sender<AppEvent>,
) {
    let tex_id = image_cache.get_or_request(ui.ctx(), "w342", poster_path, runtime, tx);

    if let Some(tid) = tex_id {
        let img = egui::Image::new((tid, poster_rect.size())).corner_radius(corner_radius);
        img.paint_at(ui, poster_rect);
    } else {
        ui.painter().rect_filled(
            poster_rect,
            corner_radius,
            Color32::from_rgb(0x16, 0x1C, 0x29),
        );
        let placeholder_text = if poster_path.is_empty() {
            "No Poster"
        } else {
            "Loading..."
        };
        ui.painter().text(
            poster_rect.center(),
            egui::Align2::CENTER_CENTER,
            placeholder_text,
            egui::FontId::proportional(12.5),
            theme::TEXT_MUTED,
        );
    }
}

fn paint_floating_rating_badge(
    ui: &mut egui::Ui,
    poster_rect: Rect,
    rating_info: Option<(&'static str, f64)>,
    secondary_tmdb: Option<f64>,
    hover_resp: &egui::Response,
) {
    let Some((source, rating)) = rating_info else {
        return;
    };
    if rating <= 0.0 {
        return;
    }
    let text = format!("★ {:.1}", rating);
    let galley = ui.painter().layout_no_wrap(
        text,
        egui::FontId::new(11.5, egui::FontFamily::Proportional),
        theme::GOLD_RATING,
    );
    let badge_w = galley.size().x + 14.0;
    let badge_h = galley.size().y + 6.0;
    let badge_rect = Rect::from_min_size(
        Pos2::new(poster_rect.right() - 8.0 - badge_w, poster_rect.top() + 8.0),
        vec2(badge_w, badge_h),
    );
    ui.painter().rect_filled(
        badge_rect,
        CornerRadius::same(6),
        theme::RATING_PILL_FILL,
    );
    ui.painter().rect_stroke(
        badge_rect,
        CornerRadius::same(6),
        Stroke::new(1.0, theme::RATING_PILL_STROKE),
        StrokeKind::Inside,
    );
    ui.painter().galley(
        Pos2::new(badge_rect.left() + 7.0, badge_rect.top() + 3.0),
        galley,
        theme::GOLD_RATING,
    );

    if let Some(pointer_pos) = ui.ctx().pointer_hover_pos()
        && badge_rect.contains(pointer_pos)
        && hover_resp.hovered()
    {
        let tip = match secondary_tmdb {
            Some(tmdb_val) => format!("IMDb ★ {:.1} • TMDB ★ {:.1}", rating, tmdb_val),
            None => format!("{source} ★ {:.1}", rating),
        };
        hover_resp.clone().on_hover_text(tip);
    }
}

fn draw_clamped_title(
    ui: &mut egui::Ui,
    width: f32,
    title: &str,
) -> (egui::Response, egui::Response) {
    let (title_rect, title_box_resp) =
        ui.allocate_exact_size(vec2(width, TITLE_HEIGHT), Sense::click());
    let mut title_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(title_rect)
            .layout(Layout::top_down(Align::LEFT)),
    );
    title_ui.set_clip_rect(title_rect.intersect(ui.clip_rect()));

    let mut title_job = std::sync::Arc::unwrap_or_clone(
        egui::WidgetText::from(
            RichText::new(title)
                .size(13.5)
                .strong()
                .color(theme::TEXT_PRIMARY),
        )
        .into_layout_job(
            title_ui.style(),
            egui::FontSelection::Default,
            Align::TOP,
        ),
    );
    title_job.wrap.max_rows = 2;

    let title_label_resp = title_ui.add(
        egui::Label::new(title_job)
            .wrap()
            .selectable(false)
            .sense(Sense::click()),
    );
    if title_box_resp.hovered() || title_label_resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    (title_box_resp, title_label_resp)
}

pub(crate) fn draw_status_pill_trigger(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    rounding: CornerRadius,
    status: WatchStatus,
    font_size: f32,
    menu_open: bool,
) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(
        status.as_str().to_string(),
        egui::FontId::new(font_size, egui::FontFamily::Proportional),
        Color32::from_rgb(0xF8, 0xFA, 0xFC),
    );
    let actual_w = if size.x <= 0.0 {
        (galley.size().x + 48.0).max(124.0)
    } else {
        size.x
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(actual_w, size.y), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let active = resp.hovered() || menu_open;

    ui.painter().rect(
        rect,
        rounding,
        if active {
            Color32::from_rgb(0x1B, 0x22, 0x30)
        } else {
            Color32::from_rgb(0x14, 0x19, 0x23)
        },
        Stroke::new(
            1.0,
            if menu_open {
                theme::BORDER_HOVER
            } else if active {
                Color32::from_rgb(0x3B, 0x47, 0x5E)
            } else {
                Color32::from_rgb(0x2A, 0x33, 0x44)
            },
        ),
        StrokeKind::Inside,
    );

    let dot_center = Pos2::new(rect.left() + 11.0 + 3.5, rect.center().y);
    theme::paint_status_dot(ui.painter(), dot_center, status);

    let text_x = dot_center.x + 3.5 + 7.0;
    ui.painter().galley(
        Pos2::new(text_x, rect.center().y - galley.size().y * 0.5),
        galley,
        Color32::from_rgb(0xF8, 0xFA, 0xFC),
    );

    theme::paint_dropdown_chevron(
        ui.painter(),
        Pos2::new(rect.right() - 11.0 - 3.5, rect.center().y),
        Color32::from_rgb(0x9C, 0xA3, 0xAF),
    );

    resp
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusPickerChoice {
    SetStatus(WatchStatus),
    SetWatchPriority(WatchPriority),
    RemoveFromLibrary,
}

fn watch_priority_colors(priority: WatchPriority) -> (Color32, Color32, Color32) {
    match priority {
        WatchPriority::WatchFirst => (
            Color32::from_rgba_unmultiplied(22, 18, 10, 232),
            Color32::from_rgb(0xE8, 0xB0, 0x4B),
            Color32::from_rgb(0xFD, 0xE6, 0x8A),
        ),
        WatchPriority::High => (
            Color32::from_rgba_unmultiplied(24, 18, 14, 228),
            Color32::from_rgb(0xFB, 0x92, 0x3C),
            Color32::from_rgb(0xFD, 0xBA, 0x74),
        ),
        WatchPriority::Medium => (
            Color32::from_rgba_unmultiplied(14, 20, 30, 228),
            Color32::from_rgb(0x60, 0xA5, 0xFA),
            Color32::from_rgb(0x93, 0xC5, 0xFD),
        ),
        WatchPriority::Normal => (
            Color32::from_rgb(0x1D, 0x24, 0x32),
            Color32::from_rgb(0x33, 0x41, 0x55),
            Color32::from_rgb(0xCB, 0xD5, 0xE1),
        ),
    }
}

fn paint_watch_priority_badge(ui: &mut egui::Ui, poster_rect: Rect, priority: WatchPriority) {
    let Some(badge_text) = priority.badge_label() else {
        return;
    };
    let (fill, stroke_col, text_col) = watch_priority_colors(priority);
    let mut job = egui::text::LayoutJob::default();
    job.append(
        badge_text,
        0.0,
        egui::TextFormat {
            font_id: egui::FontId::new(10.5, egui::FontFamily::Proportional),
            color: text_col,
            ..Default::default()
        },
    );
    let galley = ui.painter().layout_job(job);
    let badge_w = galley.size().x + 14.0;
    let badge_h = galley.size().y + 6.0;
    let badge_rect = Rect::from_min_size(
        Pos2::new(poster_rect.left() + 8.0, poster_rect.top() + 8.0),
        vec2(badge_w, badge_h),
    );
    ui.painter().rect(
        badge_rect,
        CornerRadius::same(6),
        fill,
        Stroke::new(1.0, stroke_col),
        StrokeKind::Inside,
    );
    ui.painter().galley(
        Pos2::new(badge_rect.left() + 7.0, badge_rect.top() + 3.0),
        galley,
        text_col,
    );
}

/// Renders the 5-option dark frosted-glass status picker menu anchored to a status pill or `+ Add to Library` button.
pub fn render_status_picker_popup(
    ctx: &egui::Context,
    area_salt: &str,
    anchor_rect: Rect,
    open_key: &mut Option<String>,
    expected_key: &str,
    current_status: Option<WatchStatus>,
) -> Option<StatusPickerChoice> {
    render_status_picker_popup_with_priority(
        ctx,
        area_salt,
        anchor_rect,
        open_key,
        expected_key,
        current_status,
        None,
    )
}

pub fn render_status_picker_popup_with_priority(
    ctx: &egui::Context,
    area_salt: &str,
    anchor_rect: Rect,
    open_key: &mut Option<String>,
    expected_key: &str,
    current_status: Option<WatchStatus>,
    current_priority: Option<WatchPriority>,
) -> Option<StatusPickerChoice> {
    if open_key.as_deref() != Some(expected_key) {
        return None;
    }

    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        *open_key = None;
        return None;
    }

    let show_priority_section = current_status == Some(WatchStatus::WatchLater);
    let menu_w = 176.0_f32;
    let inner_w = 164.0_f32;
    let menu_est_h = 5.0 * 30.0
        + 4.0 * 2.0
        + 12.0
        + if show_priority_section { 126.0 } else { 0.0 }
        + if current_status.is_some() { 38.0 } else { 0.0 };
    let screen = ctx.viewport_rect();
    let pos_x = anchor_rect
        .left()
        .clamp(8.0, (screen.right() - menu_w - 8.0).max(8.0));
    let pos_y = if anchor_rect.bottom() + 6.0 + menu_est_h > screen.bottom() - 8.0
        && anchor_rect.top() - menu_est_h - 6.0 >= 8.0
    {
        anchor_rect.top() - menu_est_h - 6.0
    } else {
        anchor_rect.bottom() + 6.0
    };

    let mut chosen: Option<StatusPickerChoice> = None;

    let area_resp = egui::Area::new(egui::Id::unique(area_salt))
        .order(egui::Order::Foreground)
        .fixed_pos(Pos2::new(pos_x, pos_y))
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(Color32::from_rgb(0x12, 0x16, 0x20))
                .stroke(Stroke::new(1.0, Color32::from_rgb(0x2A, 0x33, 0x44)))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(6))
                .show(ui, |ui| {
                    ui.set_width(inner_w);
                    ui.spacing_mut().item_spacing = vec2(0.0, 2.0);

                    for status in WatchStatus::ALL {
                        let is_current = current_status == Some(status);
                        let (row_rect, row_resp) =
                            ui.allocate_exact_size(vec2(inner_w, 30.0), Sense::click());
                        let row_resp = row_resp.on_hover_cursor(CursorIcon::PointingHand);
                        if is_current {
                            ui.painter().rect(
                                row_rect,
                                CornerRadius::same(7),
                                Color32::from_rgba_unmultiplied(255, 255, 255, 18),
                                Stroke::new(
                                    1.0,
                                    Color32::from_rgba_unmultiplied(255, 255, 255, 28),
                                ),
                                StrokeKind::Inside,
                            );
                        } else if row_resp.hovered() {
                            ui.painter().rect_filled(
                                row_rect,
                                CornerRadius::same(7),
                                Color32::from_rgba_unmultiplied(255, 255, 255, 11),
                            );
                        }
                        theme::paint_status_dot(
                            ui.painter(),
                            Pos2::new(row_rect.left() + 10.0 + 3.5, row_rect.center().y),
                            status,
                        );
                        ui.painter().text(
                            Pos2::new(row_rect.left() + 25.0, row_rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            status.as_str(),
                            egui::FontId::new(13.0, egui::FontFamily::Proportional),
                            if is_current {
                                Color32::WHITE
                            } else {
                                Color32::from_rgb(0xE2, 0xE8, 0xF0)
                            },
                        );
                        if is_current {
                            ui.painter().text(
                                Pos2::new(row_rect.right() - 10.0, row_rect.center().y),
                                egui::Align2::RIGHT_CENTER,
                                "✓",
                                egui::FontId::new(12.0, egui::FontFamily::Proportional),
                                Color32::from_rgb(0xCB, 0xD5, 0xE1),
                            );
                        }
                        if row_resp.clicked() {
                            chosen = Some(StatusPickerChoice::SetStatus(status));
                        }
                    }

                    if show_priority_section {
                        ui.add_space(2.0);
                        let (div_rect, _) =
                            ui.allocate_exact_size(vec2(inner_w, 1.0), Sense::hover());
                        ui.painter().line_segment(
                            [
                                Pos2::new(div_rect.left() + 4.0, div_rect.center().y),
                                Pos2::new(div_rect.right() - 4.0, div_rect.center().y),
                            ],
                            Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 24)),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new("Watch Later Priority")
                                .size(10.5)
                                .strong()
                                .color(theme::TEXT_MUTED),
                        );
                        let active_prio = current_priority.unwrap_or(WatchPriority::Normal);
                        for prio in WatchPriority::ALL {
                            let is_cur = active_prio == prio;
                            let (_, _, prio_col) = watch_priority_colors(prio);
                            let (row_rect, row_resp) =
                                ui.allocate_exact_size(vec2(inner_w, 24.0), Sense::click());
                            let row_resp = row_resp.on_hover_cursor(CursorIcon::PointingHand);
                            if row_resp.hovered() {
                                ui.painter().rect_filled(
                                    row_rect,
                                    CornerRadius::same(6),
                                    Color32::from_rgb(0x26, 0x30, 0x44),
                                );
                            } else if is_cur {
                                ui.painter().rect_filled(
                                    row_rect,
                                    CornerRadius::same(6),
                                    Color32::from_rgba_unmultiplied(
                                        prio_col.r(),
                                        prio_col.g(),
                                        prio_col.b(),
                                        26,
                                    ),
                                );
                            }
                            let row_label = match prio {
                                WatchPriority::WatchFirst => "★ Watch First",
                                WatchPriority::High => "High",
                                WatchPriority::Medium => "Medium",
                                WatchPriority::Normal => "Normal",
                            };
                            ui.painter().text(
                                Pos2::new(row_rect.left() + 10.0, row_rect.center().y),
                                egui::Align2::LEFT_CENTER,
                                row_label,
                                egui::FontId::new(11.5, egui::FontFamily::Proportional),
                                if is_cur {
                                    prio_col
                                } else {
                                    Color32::from_rgb(0xE2, 0xE8, 0xF0)
                                },
                            );
                            if is_cur {
                                ui.painter().text(
                                    Pos2::new(row_rect.right() - 10.0, row_rect.center().y),
                                    egui::Align2::RIGHT_CENTER,
                                    "✓",
                                    egui::FontId::new(11.5, egui::FontFamily::Proportional),
                                    prio_col,
                                );
                            }
                            if row_resp.clicked() {
                                chosen = Some(StatusPickerChoice::SetWatchPriority(prio));
                            }
                        }
                    }

                    if current_status.is_some() {
                        ui.add_space(2.0);
                        let (div_rect, _) =
                            ui.allocate_exact_size(vec2(inner_w, 1.0), Sense::hover());
                        ui.painter().line_segment(
                            [
                                Pos2::new(div_rect.left() + 4.0, div_rect.center().y),
                                Pos2::new(div_rect.right() - 4.0, div_rect.center().y),
                            ],
                            Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 24)),
                        );
                        ui.add_space(2.0);

                        let (rm_rect, rm_resp) =
                            ui.allocate_exact_size(vec2(inner_w, 28.0), Sense::click());
                        let rm_resp = rm_resp.on_hover_cursor(CursorIcon::PointingHand);
                        if rm_resp.hovered() {
                            ui.painter().rect_filled(
                                rm_rect,
                                CornerRadius::same(7),
                                Color32::from_rgba_unmultiplied(225, 29, 72, 38),
                            );
                        }
                        ui.painter().text(
                            Pos2::new(rm_rect.left() + 12.0, rm_rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            "Remove from Library",
                            egui::FontId::new(12.0, egui::FontFamily::Proportional),
                            Color32::from_rgb(0xFD, 0xA4, 0xAF),
                        );
                        if rm_resp.clicked() {
                            chosen = Some(StatusPickerChoice::RemoveFromLibrary);
                        }
                    }
                });
        });

    if chosen.is_some() {
        *open_key = None;
        return chosen;
    }

    if ctx.input(|i| i.pointer.any_pressed())
        && let Some(pointer_pos) = ctx.input(|i| i.pointer.interact_pos())
    {
        let inside_popup = area_resp.response.rect.contains(pointer_pos);
        let inside_anchor = anchor_rect.contains(pointer_pos);
        if !inside_popup && !inside_anchor {
            *open_key = None;
        }
    }

    None
}

/// Renders a Discover / Trending poster card with 2:3 artwork (top corners rounded 12px),
/// floating top-right rating pill, single-line title + release year, and full-width bottom status pill.
#[allow(clippy::too_many_arguments)]
pub fn draw_discover_poster_card(
    ui: &mut egui::Ui,
    id_salt: &str,
    card_width: f32,
    item: &MediaItem,
    saved_status: Option<WatchStatus>,
    hovered_card_id: &mut Option<String>,
    image_cache: &mut ImageCache,
    runtime: &tokio::runtime::Runtime,
    tx: &mpsc::Sender<AppEvent>,
) -> Option<PosterCardAction> {
    draw_discover_poster_card_with_priority(
        ui,
        id_salt,
        card_width,
        item,
        saved_status,
        WatchPriority::Normal,
        hovered_card_id,
        image_cache,
        runtime,
        tx,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn draw_discover_poster_card_with_priority(
    ui: &mut egui::Ui,
    id_salt: &str,
    card_width: f32,
    item: &MediaItem,
    saved_status: Option<WatchStatus>,
    saved_priority: WatchPriority,
    hovered_card_id: &mut Option<String>,
    image_cache: &mut ImageCache,
    runtime: &tokio::runtime::Runtime,
    tx: &mpsc::Sender<AppEvent>,
) -> Option<PosterCardAction> {
    let mut action: Option<PosterCardAction> = None;
    let item_key = item.unique_key();
    let poster_h = (card_width * 1.5).round();
    let footer_pad_x = 10.0_f32;
    let footer_pad_y = 10.0_f32;
    let inner_w = (card_width - footer_pad_x * 2.0).max(100.0);
    let secondary_tmdb =
        (item.imdb_rating > 0.0 && item.tmdb_rating > 0.0).then_some(item.tmdb_rating);

    let status_menu_state_id = egui::Id::unique("poster_status_menu_open");
    let mut open_status_menu = ui
        .ctx()
        .data(|d| d.get_temp::<Option<String>>(status_menu_state_id).unwrap_or(None));
    let status_menu_open = open_status_menu.as_deref() == Some(id_salt);
    let mut pill_btn_rect: Option<Rect> = None;

    let is_active = hovered_card_id.as_deref() == Some(item_key.as_str()) || status_menu_open;

    let mut focus_hit = false;

    let frame = egui::Frame::new()
        .fill(if is_active {
            theme::BG_CARD_HOVER
        } else {
            theme::BG_CARD
        })
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(DISCOVER_CARD_RADIUS))
        .inner_margin(Margin::ZERO);

    let frame_resp = frame.show(ui, |ui| {
        ui.set_width(card_width);
        ui.set_max_width(card_width);

        ui.vertical(|ui| {
            ui.set_width(card_width);
            ui.set_max_width(card_width);
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);

            // 1. Poster artwork (2:3 aspect ratio, top corners rounded 12px) + floating top-right rating pill
            let (poster_rect, poster_resp) =
                ui.allocate_exact_size(vec2(card_width, poster_h), Sense::click());
            paint_poster_artwork(
                ui,
                poster_rect,
                &item.poster_path,
                CornerRadius {
                    nw: DISCOVER_CARD_RADIUS,
                    ne: DISCOVER_CARD_RADIUS,
                    sw: 0,
                    se: 0,
                },
                image_cache,
                runtime,
                tx,
            );
            paint_floating_rating_badge(
                ui,
                poster_rect,
                item.primary_rating(),
                secondary_tmdb,
                &poster_resp,
            );
            if saved_status == Some(WatchStatus::WatchLater) {
                paint_watch_priority_badge(ui, poster_rect, saved_priority);
            }
            if poster_resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if poster_resp.clicked() {
                action = Some(PosterCardAction::OpenDetails);
            }
            if poster_resp.has_focus() {
                focus_hit = true;
            }

            // 2. Left-Aligned Footer (10px horizontal & vertical padding)
            egui::Frame::new()
                .fill(Color32::TRANSPARENT)
                .inner_margin(Margin::symmetric(footer_pad_x as i8, footer_pad_y as i8))
                .show(ui, |ui| {
                    ui.set_width(inner_w);
                    ui.set_max_width(inner_w);
                    ui.spacing_mut().item_spacing = vec2(0.0, 2.0);

                    // Title (Left-aligned 13.5px bold #F8FAFC, single-line ellipsis)
                    ui.allocate_ui_with_layout(
                        vec2(inner_w, 18.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.set_max_width(inner_w);
                            let title_resp = ui.add(
                                egui::Label::new(
                                    RichText::new(&item.title)
                                        .size(13.5)
                                        .strong()
                                        .color(theme::TEXT_PRIMARY),
                                )
                                .truncate()
                                .selectable(false)
                                .sense(Sense::click()),
                            );
                            if title_resp.hovered() {
                                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                            }
                            if title_resp.clicked() {
                                action = Some(PosterCardAction::OpenDetails);
                            }
                            if title_resp.has_focus() {
                                focus_hit = true;
                            }
                        },
                    );

                    // Release Year (Left-aligned 12.0px #9CA3AF, 2.0px gap)
                    let year_text = if !item.release_year.trim().is_empty() {
                        item.release_year.trim()
                    } else {
                        "—"
                    };
                    ui.allocate_ui_with_layout(
                        vec2(inner_w, 16.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.set_max_width(inner_w);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(year_text)
                                        .size(12.0)
                                        .color(theme::TEXT_MUTED),
                                )
                                .truncate()
                                .selectable(false),
                            );
                        },
                    );

                    // 8.0px top gap (2.0 from item_spacing + 6.0) above 28.0px bottom status slot
                    ui.add_space(6.0);

                    let pill_h = 28.0;
                    if let Some(status) = saved_status {
                        let pill_resp = draw_status_pill_trigger(
                            ui,
                            vec2(inner_w, pill_h),
                            CornerRadius::same(8),
                            status,
                            11.5,
                            status_menu_open,
                        );
                        pill_btn_rect = Some(pill_resp.rect);
                        if pill_resp.has_focus() {
                            focus_hit = true;
                        }
                        if pill_resp.clicked() {
                            open_status_menu = if status_menu_open {
                                None
                            } else {
                                Some(id_salt.to_string())
                            };
                        }
                    } else if is_active {
                        let add_btn = egui::Button::new(
                            RichText::new("+ Add to Library")
                                .size(11.5)
                                .color(if status_menu_open {
                                    Color32::WHITE
                                } else {
                                    Color32::from_rgb(0xCB, 0xD5, 0xE1)
                                }),
                        )
                        .fill(if status_menu_open {
                            Color32::from_rgb(0x28, 0x31, 0x42)
                        } else {
                            Color32::from_rgb(0x20, 0x26, 0x32)
                        })
                        .stroke(Stroke::new(
                            1.0,
                            if status_menu_open {
                                theme::BORDER_HOVER
                            } else {
                                theme::GOLD_BORDER_SUBTLE
                            },
                        ))
                        .corner_radius(CornerRadius::same(8))
                        .min_size(vec2(inner_w, pill_h));

                        let add_resp = ui
                            .add(add_btn)
                            .on_hover_cursor(CursorIcon::PointingHand);
                        pill_btn_rect = Some(add_resp.rect);
                        if add_resp.has_focus() {
                            focus_hit = true;
                        }
                        if add_resp.clicked() {
                            open_status_menu = if status_menu_open {
                                None
                            } else {
                                Some(id_salt.to_string())
                            };
                        }
                    } else {
                        // Clean empty dark footer space at rest while reserving uniform 28.0px slot height
                        ui.allocate_space(vec2(inner_w, pill_h));
                    }
                });
        });
    });

    if let Some(anchor_rect) = pill_btn_rect
        && let Some(choice) = render_status_picker_popup_with_priority(
            ui.ctx(),
            &format!("poster_status_popup_{id_salt}"),
            anchor_rect,
            &mut open_status_menu,
            id_salt,
            saved_status,
            Some(saved_priority),
        )
    {
        action = Some(match choice {
            StatusPickerChoice::SetStatus(st) => PosterCardAction::SetStatus(st),
            StatusPickerChoice::SetWatchPriority(p) => PosterCardAction::SetWatchPriority(p),
            StatusPickerChoice::RemoveFromLibrary => PosterCardAction::RemoveFromLibrary,
        });
    }
    let status_menu_still_open = open_status_menu.as_deref() == Some(id_salt);
    ui.ctx()
        .data_mut(|d| d.insert_temp(status_menu_state_id, open_status_menu));

    let card_rect = Rect::from_min_size(
        frame_resp.response.rect.min,
        vec2(card_width, frame_resp.response.rect.height()),
    );
    let pointer_in_card = ui.rect_contains_pointer(card_rect);
    let this_active = pointer_in_card || focus_hit || status_menu_still_open;

    if this_active {
        *hovered_card_id = Some(item_key);
    } else if hovered_card_id.as_deref() == Some(item_key.as_str()) {
        *hovered_card_id = None;
    }

    let border_stroke = Stroke::new(
        1.0,
        if this_active {
            theme::BORDER_HOVER
        } else {
            theme::BORDER_CARD
        },
    );
    if this_active {
        ui.painter().rect_stroke(
            card_rect,
            CornerRadius::same(DISCOVER_CARD_RADIUS),
            Stroke::new(2.0, Color32::from_rgba_unmultiplied(0xE8, 0xB0, 0x4B, 28)),
            StrokeKind::Outside,
        );
    }
    ui.painter().rect_stroke(
        card_rect,
        CornerRadius::same(DISCOVER_CARD_RADIUS),
        border_stroke,
        StrokeKind::Inside,
    );

    if matches!(action, Some(PosterCardAction::OpenDetails)) {
        crate::ui::details_modal::record_details_origin_rect(ui.ctx(), card_rect);
    }

    action
}

pub fn draw_poster_card(
    ui: &mut egui::Ui,
    id_salt: &str,
    mode: PosterCardMode<'_>,
    image_cache: &mut ImageCache,
    runtime: &tokio::runtime::Runtime,
    tx: &mpsc::Sender<AppEvent>,
) -> Option<PosterCardAction> {
    if let PosterCardMode::Discover { item, saved_status } = mode {
        let state_id = ui.make_persistent_id("discover_card_hover_fallback");
        let mut hovered = ui.data(|d| d.get_temp::<Option<String>>(state_id).unwrap_or(None));
        let act = draw_discover_poster_card(
            ui,
            id_salt,
            CARD_WIDTH,
            item,
            saved_status,
            &mut hovered,
            image_cache,
            runtime,
            tx,
        );
        ui.data_mut(|d| d.insert_temp(state_id, hovered));
        return act;
    }

    let mut action: Option<PosterCardAction> = None;

    let PosterCardMode::Library { entry } = mode else {
        unreachable!();
    };
    let title = entry.title.as_str();
    let poster_path = entry.poster_path.as_str();
    let release_year = entry.release_year.as_str();
    let primary_rating = entry.primary_rating();
    let secondary_tmdb =
        (entry.imdb_rating > 0.0 && entry.tmdb_rating > 0.0).then_some(entry.tmdb_rating);
    let category = entry.badge_category();
    let is_episodic = entry.is_episodic();

    let card_id = ui.make_persistent_id(format!("poster_card_{id_salt}"));
    let was_hovered = ui.data(|d| d.get_temp::<bool>(card_id).unwrap_or(false));

    let lib_menu_state_id = egui::Id::unique("library_status_menu_open");
    let mut open_lib_menu = ui
        .ctx()
        .data(|d| d.get_temp::<Option<String>>(lib_menu_state_id).unwrap_or(None));
    let lib_menu_open = open_lib_menu.as_deref() == Some(id_salt);
    let mut lib_status_btn_rect: Option<Rect> = None;

    // Paint the border inside the frame rect after layout so card width stays exactly CARD_WIDTH.
    let frame = egui::Frame::new()
        .fill(if was_hovered {
            theme::BG_CARD_HOVER
        } else {
            theme::BG_CARD
        })
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(DISCOVER_CARD_RADIUS))
        .inner_margin(Margin::same(CARD_PADDING as i8));

    let frame_resp = frame.show(ui, |ui| {
        ui.set_width(INNER_WIDTH);
        ui.set_max_width(INNER_WIDTH);

        ui.vertical(|ui| {
            ui.set_width(INNER_WIDTH);
            ui.set_max_width(INNER_WIDTH);
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);

            // 1. Poster Image (top), centered horizontally
            ui.vertical_centered(|ui| {
                let (poster_rect, poster_resp) =
                    ui.allocate_exact_size(vec2(POSTER_WIDTH, POSTER_HEIGHT), Sense::click());

                paint_poster_artwork(
                    ui,
                    poster_rect,
                    poster_path,
                    CornerRadius::same(10),
                    image_cache,
                    runtime,
                    tx,
                );
                paint_floating_rating_badge(
                    ui,
                    poster_rect,
                    primary_rating,
                    secondary_tmdb,
                    &poster_resp,
                );
                if entry.status == WatchStatus::WatchLater {
                    paint_watch_priority_badge(
                        ui,
                        poster_rect,
                        WatchPriority::from_i32(entry.watch_priority),
                    );
                }

                if entry.status == WatchStatus::Watching && entry.paused_at_seconds > 0 {
                    let ep_total_secs = if entry.is_episodic() {
                        entry.episode_duration_seconds(entry.current_season, entry.current_episode)
                    } else if entry.runtime > 0 {
                        entry.runtime * 60
                    } else {
                        0
                    };
                    let bottom_offset = if ep_total_secs > 0 { 3.0 } else { 0.0 };
                    if ep_total_secs > 0 {
                        let total_secs = ep_total_secs.max(1) as f32;
                        let frac = (entry.paused_at_seconds as f32 / total_secs).clamp(0.0, 1.0);
                        let bar_track = Rect::from_min_max(
                            Pos2::new(poster_rect.left(), poster_rect.bottom() - 3.0),
                            poster_rect.max,
                        );
                        ui.painter().rect_filled(
                            bar_track,
                            CornerRadius::ZERO,
                            Color32::from_rgba_unmultiplied(9, 11, 16, 190),
                        );
                        let fill_w = (bar_track.width() * frac).max(3.0);
                        let bar_fill = Rect::from_min_size(bar_track.min, vec2(fill_w, 3.0));
                        ui.painter().rect_filled(
                            bar_fill,
                            CornerRadius::ZERO,
                            theme::PRIMARY,
                        );
                    }

                    let badge_label =
                        format!("⏱ Paused {}", format_timestamp(entry.paused_at_seconds));
                    let galley = ui.painter().layout_no_wrap(
                        badge_label,
                        egui::FontId::proportional(11.0),
                        Color32::from_rgb(0xE2, 0xE8, 0xF0),
                    );
                    let badge_w = (galley.size().x + 12.0).min(poster_rect.width() - 12.0);
                    let badge_h = galley.size().y + 6.0;
                    let badge_rect = Rect::from_min_size(
                        Pos2::new(
                            poster_rect.left() + 6.0,
                            poster_rect.bottom() - bottom_offset - 6.0 - badge_h,
                        ),
                        vec2(badge_w, badge_h),
                    );
                    ui.painter().rect_filled(
                        badge_rect,
                        CornerRadius::same(6),
                        Color32::from_rgba_unmultiplied(9, 11, 16, 215),
                    );
                    ui.painter().rect_stroke(
                        badge_rect,
                        CornerRadius::same(6),
                        Stroke::new(1.0, Color32::from_rgba_unmultiplied(91, 91, 246, 140)),
                        StrokeKind::Inside,
                    );
                    ui.painter().galley(
                        Pos2::new(badge_rect.left() + 6.0, badge_rect.top() + 3.0),
                        galley,
                        Color32::from_rgb(0xE2, 0xE8, 0xF0),
                    );
                }

                if poster_resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                if poster_resp.clicked() {
                    action = Some(PosterCardAction::OpenDetails);
                }
            });

            // 2. Metadata Row (below poster): Category badge + year
            ui.allocate_ui_with_layout(
                vec2(INNER_WIDTH, 22.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.set_width(INNER_WIDTH);
                    ui.set_max_width(INNER_WIDTH);
                    ui.set_height(22.0);
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);

                    let (bg, fg, tag_label) = theme::category_badge_colors(category);
                    theme::draw_badge(ui, tag_label, bg, fg);

                    if !release_year.is_empty() {
                        ui.add_space(6.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(release_year)
                                    .size(11.5)
                                    .color(theme::TEXT_MUTED),
                            )
                            .extend()
                            .selectable(false),
                        );
                    }
                },
            );

            // 3. Title (below metadata): wrapped 2-line container of fixed height
            let (title_box_resp, title_label_resp) = draw_clamped_title(ui, INNER_WIDTH, title);
            if title_box_resp.clicked() || title_label_resp.clicked() {
                action = Some(PosterCardAction::OpenDetails);
            }

            // 4. Library Controls + Status Dropdown (bottom)
            ui.allocate_ui_with_layout(
                vec2(INNER_WIDTH, 24.0),
                Layout::right_to_left(Align::Center),
                |ui| {
                    ui.set_width(INNER_WIDTH);
                    ui.set_max_width(INNER_WIDTH);
                    ui.set_height(24.0);
                    ui.spacing_mut().item_spacing = vec2(4.0, 0.0);

                    if is_episodic {
                        let at_cap = entry.total_episodes > 0
                            && entry.current_episode >= entry.total_episodes;
                        ui.scope(|ui| {
                            ui.spacing_mut().button_padding = vec2(7.0, 2.0);
                            let ep_btn = egui::Button::new(
                                RichText::new("+1 Ep")
                                    .size(11.0)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(if at_cap {
                                Color32::from_rgb(0x2D, 0x35, 0x45)
                            } else {
                                theme::PRIMARY
                            })
                            .corner_radius(CornerRadius::same(6));
                            if ui.add_enabled(!at_cap, ep_btn).clicked() {
                                action = Some(PosterCardAction::IncrementEpisode);
                            }
                        });
                    }

                    let left_width = ui.available_width().max(0.0);
                    ui.allocate_ui_with_layout(
                        vec2(left_width, 24.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.set_max_width(left_width);
                            ui.set_height(24.0);
                            ui.spacing_mut().item_spacing = vec2(5.0, 0.0);

                            if entry.personal_rating > 0 {
                                theme::draw_badge(
                                    ui,
                                    &format!("★ {}/10", entry.personal_rating),
                                    Color32::from_rgb(0x2E, 0x24, 0x10),
                                    theme::GOLD_RATING,
                                );
                            }

                            if is_episodic {
                                let ep_text = if entry.total_episodes > 0 {
                                    format!(
                                        "S{} • Ep {}/{}",
                                        entry.current_season.max(1),
                                        entry.current_episode,
                                        entry.total_episodes
                                    )
                                } else {
                                    format!(
                                        "S{} • Ep {}",
                                        entry.current_season.max(1),
                                        entry.current_episode
                                    )
                                };
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(ep_text)
                                            .size(11.5)
                                            .color(theme::TEXT_MUTED),
                                    )
                                    .truncate()
                                    .selectable(false),
                                );
                            }
                        },
                    );
                },
            );

            if entry.status == WatchStatus::WatchLater {
                let cur_prio = WatchPriority::from_i32(entry.watch_priority);
                let (prio_fill, prio_border, prio_fg) = watch_priority_colors(cur_prio);
                let prio_label = match cur_prio {
                    WatchPriority::WatchFirst => "★ Watch First",
                    WatchPriority::High => "High",
                    WatchPriority::Medium => "Medium",
                    WatchPriority::Normal => "Priority",
                };
                let prio_w = if cur_prio == WatchPriority::WatchFirst {
                    88.0
                } else {
                    68.0
                };
                let status_w = (INNER_WIDTH - prio_w - 6.0).max(80.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 0.0);
                    let status_resp = draw_status_pill_trigger(
                        ui,
                        vec2(status_w, 24.0),
                        CornerRadius::same(8),
                        entry.status,
                        11.5,
                        lib_menu_open,
                    );
                    lib_status_btn_rect = Some(status_resp.rect);
                    if status_resp.clicked() {
                        open_lib_menu = if lib_menu_open {
                            None
                        } else {
                            Some(id_salt.to_string())
                        };
                    }

                    let prio_btn = egui::Button::new(
                        RichText::new(prio_label)
                            .size(11.0)
                            .strong()
                            .color(prio_fg),
                    )
                    .fill(prio_fill)
                    .stroke(Stroke::new(
                        1.0,
                        if lib_menu_open {
                            theme::BORDER_HOVER
                        } else {
                            prio_border
                        },
                    ))
                    .corner_radius(CornerRadius::same(8))
                    .min_size(vec2(prio_w, 24.0));
                    let prio_resp = ui
                        .add(prio_btn)
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text("Set Watch Later priority");
                    if prio_resp.clicked() {
                        lib_status_btn_rect = Some(prio_resp.rect);
                        open_lib_menu = if lib_menu_open {
                            None
                        } else {
                            Some(id_salt.to_string())
                        };
                    }
                });
            } else {
                let status_resp = draw_status_pill_trigger(
                    ui,
                    vec2(INNER_WIDTH, 24.0),
                    CornerRadius::same(8),
                    entry.status,
                    12.0,
                    lib_menu_open,
                );
                lib_status_btn_rect = Some(status_resp.rect);
                if status_resp.clicked() {
                    open_lib_menu = if lib_menu_open {
                        None
                    } else {
                        Some(id_salt.to_string())
                    };
                }
            }

            let rm_btn = egui::Button::new(
                RichText::new("Remove")
                    .size(11.5)
                    .color(theme::TEXT_DANGER),
            )
            .fill(Color32::from_rgb(0x29, 0x16, 0x1B))
            .stroke(Stroke::new(1.0, Color32::from_rgb(0x7F, 0x1D, 0x1D)))
            .min_size(vec2(INNER_WIDTH, 24.0));
            if ui.add(rm_btn).clicked() {
                action = Some(PosterCardAction::RemoveFromLibrary);
            }
        });
    });

    if let Some(anchor_rect) = lib_status_btn_rect
        && let Some(choice) = render_status_picker_popup_with_priority(
            ui.ctx(),
            &format!("lib_status_popup_{id_salt}"),
            anchor_rect,
            &mut open_lib_menu,
            id_salt,
            Some(entry.status),
            Some(WatchPriority::from_i32(entry.watch_priority)),
        )
    {
        action = Some(match choice {
            StatusPickerChoice::SetStatus(st) => PosterCardAction::SetStatus(st),
            StatusPickerChoice::SetWatchPriority(p) => PosterCardAction::SetWatchPriority(p),
            StatusPickerChoice::RemoveFromLibrary => PosterCardAction::RemoveFromLibrary,
        });
    }
    let lib_menu_still_open = open_lib_menu.as_deref() == Some(id_salt);
    ui.ctx()
        .data_mut(|d| d.insert_temp(lib_menu_state_id, open_lib_menu));

    let hovered_now = frame_resp.response.hovered()
        || ui.rect_contains_pointer(frame_resp.response.rect)
        || lib_menu_still_open;
    ui.data_mut(|d| d.insert_temp(card_id, hovered_now));

    let border_stroke = Stroke::new(
        if hovered_now { 1.5 } else { 1.0 },
        if hovered_now {
            theme::BORDER_HOVER
        } else {
            theme::BORDER_SUBTLE
        },
    );
    let lib_card_rect = Rect::from_min_size(
        frame_resp.response.rect.min,
        vec2(CARD_WIDTH, frame_resp.response.rect.height()),
    );
    if hovered_now {
        ui.painter().rect_stroke(
            lib_card_rect,
            CornerRadius::same(DISCOVER_CARD_RADIUS),
            Stroke::new(2.0, Color32::from_rgba_unmultiplied(0xE8, 0xB0, 0x4B, 28)),
            StrokeKind::Outside,
        );
    }
    ui.painter().rect_stroke(
        lib_card_rect,
        CornerRadius::same(DISCOVER_CARD_RADIUS),
        border_stroke,
        StrokeKind::Inside,
    );

    if matches!(action, Some(PosterCardAction::OpenDetails)) {
        crate::ui::details_modal::record_details_origin_rect(ui.ctx(), lib_card_rect);
    }

    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::MediaItem;
    use egui::{Pos2, RawInput, Shape};
    use std::collections::HashMap;

    fn sample_media_item(id: i64, media_type: &str, is_anime: bool, title: &str) -> MediaItem {
        MediaItem {
            imdb_id: format!("tt000{id:04}"),
            tmdb_id: id,
            media_type: media_type.to_string(),
            is_anime,
            title: title.to_string(),
            original_title: title.to_string(),
            tagline: String::new(),
            overview: String::new(),
            release_year: "2026".to_string(),
            poster_path: String::new(),
            backdrop_path: String::new(),
            imdb_rating: 8.4,
            tmdb_rating: 8.1,
            data_source: "IMDb".to_string(),
            genres: vec!["Action".to_string()],
            runtime: 120,
            total_seasons: 2,
            total_episodes: 24,
            season_episode_counts: Vec::new(),
            season_episode_runtimes: Vec::new(),
            cast: Vec::new(),
            trailer_url: None,
            watch_providers: None,
            rotten_tomatoes: None,
            metacritic_score: None,
        }
    }

    fn test_image_cache() -> ImageCache {
        let _ = crate::tmdb::TmdbClient::new();
        ImageCache::new(std::env::temp_dir().join("cinevault_test_cache")).unwrap()
    }

    fn run_headless_frame(
        ctx: &egui::Context,
        size: egui::Vec2,
        f: impl FnMut(&mut egui::Ui),
    ) -> Vec<egui::epaint::ClippedShape> {
        let mut out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                ..Default::default()
            },
            f,
        );
        out.textures_delta.clear();
        out.shapes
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
    fn grid_columns_fit_within_available_width() {
        for width in [400.0_f32, 988.0, 1024.0, 1324.0, 1360.0, 1884.0, 2524.0] {
            let available = (width - 32.0).max(CARD_WIDTH);
            let cols = grid_columns(width);
            assert!(cols >= 1);
            let used = cols as f32 * CARD_WIDTH + (cols.saturating_sub(1)) as f32 * SPACING;
            assert!(
                used <= available + 0.001,
                "width={width}, cols={cols}, used={used} > available={available}"
            );
            let next_used = (cols + 1) as f32 * CARD_WIDTH + cols as f32 * SPACING;
            assert!(
                next_used > available - 0.001,
                "width={width}, cols={cols}, next_used={next_used} <= available={available}"
            );
        }
    }

    #[test]
    fn discover_grid_layout_is_6_columns_and_horizontal_on_narrow() {
        let (cols_narrow, card_narrow, strip_narrow) = discover_grid_layout(760.0);
        assert!(strip_narrow);
        assert_eq!(cols_narrow, 1);
        assert!(card_narrow >= 140.0);

        for width in [960.0_f32, 1024.0, 1324.0, 1480.0] {
            let (cols, card_w, strip) = discover_grid_layout(width);
            assert!(!strip);
            assert_eq!(cols, 6);
            let total_used = cols as f32 * card_w + (cols - 1) as f32 * TRENDING_SPACING;
            assert!(
                total_used <= width + 0.5,
                "width={width} exceeded by total_used={total_used}"
            );
        }
    }

    #[test]
    fn discover_cards_vertical_portrait_and_status_pills() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();
        let mut cache = test_image_cache();

        let short_item = sample_media_item(1, "movie", false, "Dune");
        let long_item = sample_media_item(
            2,
            "tv",
            false,
            "A Remarkably Long Web Series Title That Truncates Single Line Cleanly",
        );

        let mut short_rect = Rect::NOTHING;
        let mut long_rect = Rect::NOTHING;
        let mut hovered_id: Option<String> = None;
        let mut shapes = Vec::new();

        for _ in 0..2 {
            shapes = run_headless_frame(&ctx, vec2(1024.0, 680.0), |ui| {
                ui.horizontal_top(|ui| {
                    let r1 = ui.scope(|ui| {
                        draw_discover_poster_card(
                            ui,
                            "d1",
                            180.0,
                            &short_item,
                            None,
                            &mut hovered_id,
                            &mut cache,
                            &rt,
                            &tx,
                        );
                    });
                    short_rect = r1.response.rect;

                    let r2 = ui.scope(|ui| {
                        draw_discover_poster_card(
                            ui,
                            "d2",
                            180.0,
                            &long_item,
                            Some(WatchStatus::Watching),
                            &mut hovered_id,
                            &mut cache,
                            &rt,
                            &tx,
                        );
                    });
                    long_rect = r2.response.rect;
                });
            });
        }

        // Exact width, 2:3 portrait orientation, equal heights regardless of title length
        assert!((short_rect.width() - 180.0).abs() < 0.5, "short={short_rect:?}");
        assert!((long_rect.width() - 180.0).abs() < 0.5, "long={long_rect:?}");
        assert!(short_rect.height() > short_rect.width());
        assert!(
            (short_rect.height() - long_rect.height()).abs() < 0.5,
            "short_h={} long_h={}",
            short_rect.height(),
            long_rect.height()
        );

        let texts = collect_text_rects(&shapes);
        // Untracked card footer is clean/empty at rest; tracked card shows "Watching"
        assert!(!texts
            .iter()
            .any(|(t, r)| t == "+ Add to Library" && short_rect.contains(r.center())));
        assert!(texts
            .iter()
            .any(|(t, r)| t == "Watching" && long_rect.contains(r.center())));
        // Redundant category badges are removed from grid cards
        assert!(!texts
            .iter()
            .any(|(t, r)| t == "Web Series" && long_rect.contains(r.center())));

        // Verify floating rating badge, left-aligned year, title, and poster stack cleanly
        let title_rect = texts
            .iter()
            .find(|(t, r)| t == "Dune" && short_rect.contains(r.center()))
            .expect("missing Dune title")
            .1;
        let short_year_rect = texts
            .iter()
            .find(|(t, r)| t == "2026" && short_rect.contains(r.center()))
            .expect("missing 2026 in short card")
            .1;
        assert!((title_rect.left() - short_year_rect.left()).abs() < 2.0);
        assert!(title_rect.left() < short_rect.left() + 18.0);

        let year_rect = texts
            .iter()
            .find(|(t, r)| t == "2026" && long_rect.contains(r.center()))
            .unwrap_or_else(|| panic!("missing 2026 in long card {long_rect:?}; texts={texts:?}"))
            .1;
        let rating_rect = texts
            .iter()
            .find(|(t, r)| t == "★ 8.4" && long_rect.contains(r.center()))
            .unwrap_or_else(|| panic!("missing rating in long card {long_rect:?}; texts={texts:?}"))
            .1;
        let poster_label = texts
            .iter()
            .find(|(t, r)| t == "No Poster" && long_rect.contains(r.center()))
            .expect("missing poster placeholder in long card")
            .1;

        assert!(rating_rect.top() < poster_label.top());
        assert!(rating_rect.right() <= long_rect.right());
        assert!(poster_label.bottom() < year_rect.top());

        // Hovering untracked card reveals "+ Add to Library" without changing card height
        hovered_id = Some(short_item.unique_key());
        let hovered_shapes = run_headless_frame(&ctx, vec2(1024.0, 680.0), |ui| {
            hovered_id = Some(short_item.unique_key());
            draw_discover_poster_card(
                ui,
                "d1",
                180.0,
                &short_item,
                None,
                &mut hovered_id,
                &mut cache,
                &rt,
                &tx,
            );
        });
        let hovered_texts = collect_text_rects(&hovered_shapes);
        assert!(hovered_texts
            .iter()
            .any(|(t, r)| t == "+ Add to Library" && short_rect.contains(r.center())));
    }

    #[test]
    fn hover_card_add_button_opens_6_status_picker_and_selects_status() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();
        let mut cache = test_image_cache();
        let item = sample_media_item(99, "tv", false, "Andor");
        let mut hovered_id: Option<String> = Some(item.unique_key());

        // Frame 1: reveal "+ Add to Library" and locate its center
        let mut shapes = run_headless_frame(&ctx, vec2(1024.0, 680.0), |ui| {
            hovered_id = Some(item.unique_key());
            draw_discover_poster_card(
                ui,
                "p_add_test",
                180.0,
                &item,
                None,
                &mut hovered_id,
                &mut cache,
                &rt,
                &tx,
            );
        });
        let add_pos = collect_text_rects(&shapes)
            .into_iter()
            .find(|(t, _)| t == "+ Add to Library")
            .expect("missing + Add to Library")
            .1
            .center();

        // Hover over the card at add_pos for 2 frames so "+ Add to Library" is rendered and registered for hit-testing
        for _ in 0..2 {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1024.0, 680.0))),
                    events: vec![egui::Event::PointerMoved(add_pos)],
                    ..Default::default()
                },
                |ui| {
                    draw_discover_poster_card(
                        ui,
                        "p_add_test",
                        180.0,
                        &item,
                        None,
                        &mut hovered_id,
                        &mut cache,
                        &rt,
                        &tx,
                    );
                },
            );
            out.textures_delta.clear();
        }

        // Click "+ Add to Library"
        for pressed in [true, false] {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1024.0, 680.0))),
                    events: vec![
                        egui::Event::PointerMoved(add_pos),
                        egui::Event::PointerButton {
                            pos: add_pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ui| {
                    draw_discover_poster_card(
                        ui,
                        "p_add_test",
                        180.0,
                        &item,
                        None,
                        &mut hovered_id,
                        &mut cache,
                        &rt,
                        &tx,
                    );
                },
            );
            out.textures_delta.clear();
        }
        // Settle two frames for Area sizing
        for _ in 0..2 {
            shapes = run_headless_frame(&ctx, vec2(1024.0, 680.0), |ui| {
                draw_discover_poster_card(
                    ui,
                    "p_add_test",
                    180.0,
                    &item,
                    None,
                    &mut hovered_id,
                    &mut cache,
                    &rt,
                    &tx,
                );
            });
        }

        let menu_texts = collect_text_rects(&shapes);
        for status in WatchStatus::ALL {
            assert!(
                menu_texts.iter().any(|(t, _)| t == status.as_str()),
                "missing status '{}' in popup menu: {menu_texts:?}",
                status.as_str()
            );
        }

        // Click "Watching" option inside popup
        let watching_pos = menu_texts
            .iter()
            .find(|(t, _)| t == "Watching")
            .unwrap()
            .1
            .center();
        let mut picked_action: Option<PosterCardAction> = None;
        for pressed in [true, false] {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1024.0, 680.0))),
                    events: vec![
                        egui::Event::PointerMoved(watching_pos),
                        egui::Event::PointerButton {
                            pos: watching_pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ui| {
                    if let Some(act) = draw_discover_poster_card(
                        ui,
                        "p_add_test",
                        180.0,
                        &item,
                        None,
                        &mut hovered_id,
                        &mut cache,
                        &rt,
                        &tx,
                    ) {
                        picked_action = Some(act);
                    }
                },
            );
            out.textures_delta.clear();
        }
        assert!(matches!(
            picked_action,
            Some(PosterCardAction::SetStatus(WatchStatus::Watching))
        ));
    }

    #[test]
    fn saved_discover_card_status_pill_opens_picker_and_switches_status() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();
        let mut cache = test_image_cache();
        let item = sample_media_item(404, "movie", false, "Saved Title");
        let mut hovered_id: Option<String> = None;

        // 1. Render saved card at rest with Watching status
        let mut shapes = Vec::new();
        for _ in 0..2 {
            shapes = run_headless_frame(&ctx, vec2(1024.0, 680.0), |ui| {
                draw_discover_poster_card(
                    ui,
                    "p_saved_test",
                    180.0,
                    &item,
                    Some(WatchStatus::Watching),
                    &mut hovered_id,
                    &mut cache,
                    &rt,
                    &tx,
                );
            });
        }
        let texts = collect_text_rects(&shapes);
        let pill_pos = texts
            .iter()
            .find(|(t, _)| t == "Watching")
            .expect("missing saved Watching pill")
            .1
            .center();

        // 2. Click saved status pill -> opens 6-status foreground popup + Remove from Library
        for pressed in [true, false] {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1024.0, 680.0))),
                    events: vec![
                        egui::Event::PointerMoved(pill_pos),
                        egui::Event::PointerButton {
                            pos: pill_pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ui| {
                    draw_discover_poster_card(
                        ui,
                        "p_saved_test",
                        180.0,
                        &item,
                        Some(WatchStatus::Watching),
                        &mut hovered_id,
                        &mut cache,
                        &rt,
                        &tx,
                    );
                },
            );
            out.textures_delta.clear();
        }
        // Settle frame so popup Area paints
        shapes = run_headless_frame(&ctx, vec2(1024.0, 680.0), |ui| {
            draw_discover_poster_card(
                ui,
                "p_saved_test",
                180.0,
                &item,
                Some(WatchStatus::Watching),
                &mut hovered_id,
                &mut cache,
                &rt,
                &tx,
            );
        });

        let menu_texts = collect_text_rects(&shapes);
        for status in WatchStatus::ALL {
            assert!(
                menu_texts.iter().any(|(t, _)| t == status.as_str()),
                "missing status '{}' in saved picker menu: {menu_texts:?}",
                status.as_str()
            );
        }
        assert!(menu_texts.iter().any(|(t, _)| t == "Remove from Library"));

        // 3. Click "Completed" in popup -> emits SetStatus(Completed)
        let completed_pos = menu_texts
            .iter()
            .find(|(t, _)| t == "Completed")
            .unwrap()
            .1
            .center();
        let mut picked_action: Option<PosterCardAction> = None;
        for pressed in [true, false] {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1024.0, 680.0))),
                    events: vec![
                        egui::Event::PointerMoved(completed_pos),
                        egui::Event::PointerButton {
                            pos: completed_pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ui| {
                    if let Some(act) = draw_discover_poster_card(
                        ui,
                        "p_saved_test",
                        180.0,
                        &item,
                        Some(WatchStatus::Watching),
                        &mut hovered_id,
                        &mut cache,
                        &rt,
                        &tx,
                    ) {
                        picked_action = Some(act);
                    }
                },
            );
            out.textures_delta.clear();
        }
        assert!(matches!(
            picked_action,
            Some(PosterCardAction::SetStatus(WatchStatus::Completed))
        ));
    }

    #[test]
    fn library_cards_equal_height_and_non_overlapping_controls() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();
        let mut cache = test_image_cache();

        let movie_entry = sample_media_item(10, "movie", false, "Short").to_library_entry(WatchStatus::Completed);
        let mut anime_entry = sample_media_item(
            20,
            "tv",
            true,
            "Very Long Anime Title With Lots Of Words That Should Truncate At Two Lines",
        )
        .to_library_entry(WatchStatus::Watching);
        anime_entry.personal_rating = 9;
        anime_entry.current_season = 1;
        anime_entry.current_episode = 3;
        anime_entry.total_episodes = 24;
        anime_entry.runtime = 24;
        anime_entry.paused_at_seconds = 872; // 14:32

        let mut movie_rect = Rect::NOTHING;
        let mut anime_rect = Rect::NOTHING;
        let mut shapes = Vec::new();

        for _ in 0..2 {
            shapes = run_headless_frame(&ctx, vec2(1024.0, 680.0), |ui| {
                ui.horizontal_top(|ui| {
                    movie_rect = ui
                        .scope(|ui| {
                            draw_poster_card(
                                ui,
                                "l1",
                                PosterCardMode::Library { entry: &movie_entry },
                                &mut cache,
                                &rt,
                                &tx,
                            );
                        })
                        .response
                        .rect;
                    anime_rect = ui
                        .scope(|ui| {
                            draw_poster_card(
                                ui,
                                "l2",
                                PosterCardMode::Library { entry: &anime_entry },
                                &mut cache,
                                &rt,
                                &tx,
                            );
                        })
                        .response
                        .rect;
                });
            });
        }

        assert!((movie_rect.width() - CARD_WIDTH).abs() < 0.5);
        assert!((anime_rect.width() - CARD_WIDTH).abs() < 0.5);
        assert!(
            (movie_rect.height() - anime_rect.height()).abs() < 0.5,
            "movie_h={} anime_h={}",
            movie_rect.height(),
            anime_rect.height()
        );

        let texts = collect_text_rects(&shapes);
        let personal_rect = texts
            .iter()
            .find(|(t, r)| t == "★ 9/10" && anime_rect.contains(r.center()))
            .expect("missing personal rating")
            .1;
        let ep_rect = texts
            .iter()
            .find(|(t, r)| t.contains("S1 • Ep 3/24") && anime_rect.contains(r.center()))
            .expect("missing episode progress")
            .1;
        let plus_rect = texts
            .iter()
            .find(|(t, r)| t == "+1 Ep" && anime_rect.contains(r.center()))
            .expect("missing +1 Ep button")
            .1;

        assert!(personal_rect.right() < ep_rect.left());
        assert!(ep_rect.right() < plus_rect.left());
        assert!(plus_rect.right() <= anime_rect.right());
        assert!(texts
            .iter()
            .any(|(t, r)| t == "⏱ Paused 14:32" && anime_rect.contains(r.center())));
        assert!(!texts
            .iter()
            .any(|(t, r)| t.contains("Paused") && movie_rect.contains(r.center())));
    }

    #[test]
    fn discover_grid_no_horizontal_overflow_at_min_window_size() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();
        let mut cache = test_image_cache();

        let items: Vec<MediaItem> = (1..=10)
            .map(|i| sample_media_item(i, "movie", false, &format!("Movie {i}")))
            .collect();
        let statuses = crate::db::LibraryStatusIndex::default();

        for (win_w, win_h) in [(1024.0_f32, 680.0_f32), (1360.0, 860.0), (1920.0, 1080.0)] {
            let mut hero_index = 0usize;
            let mut hovered_card_id: Option<String> = None;
            let shapes = run_headless_frame(&ctx, vec2(win_w, win_h), |ui| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(theme::BG_WINDOW))
                    .show(ui, |ui| {
                        crate::ui::discover::render_discover_view(
                            ui,
                            crate::ui::discover::DiscoverViewState {
                                category: crate::models::MediaCategory::All,
                                selected_genre: crate::models::MediaGenre::All,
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
            });

            let texts = collect_text_rects(&shapes);
            for (label, rect) in &texts {
                assert!(
                    rect.right() <= win_w - 8.0,
                    "text '{label}' clipped right at {win_w}x{win_h}: rect={rect:?}"
                );
            }
        }
    }

    #[test]
    fn library_grid_no_horizontal_overflow_at_min_window_size() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();
        let mut cache = test_image_cache();

        let entries: Vec<LibraryEntry> = (1..=10)
            .map(|i| {
                let mut e = sample_media_item(i, "tv", i % 2 == 0, &format!("Series Title {i}"))
                    .to_library_entry(WatchStatus::Watching);
                e.personal_rating = (i as i32 % 10) + 1;
                e.current_episode = i as i32;
                e
            })
            .collect();
        let counts = HashMap::from([(WatchStatus::Watching, entries.len())]);

        for (win_w, win_h) in [(1024.0_f32, 680.0_f32), (1360.0, 860.0), (1920.0, 1080.0)] {
            let shapes = run_headless_frame(&ctx, vec2(win_w, win_h), |ui| {
                egui::CentralPanel::default()
                    .frame(
                        egui::Frame::new()
                            .fill(theme::BG_WINDOW)
                            .inner_margin(Margin::same(18)),
                    )
                    .show(ui, |ui| {
                        crate::ui::library::render_library_view(
                            ui,
                            crate::ui::library::LibraryViewState {
                                entries: &entries,
                                status_filter: None,
                                total_count: entries.len(),
                                status_counts: &counts,
                                search_query: "",
                                sort: crate::models::LibrarySort::DateAdded,
                            },
                            &mut cache,
                            &rt,
                            &tx,
                        );
                    });
            });

            let texts = collect_text_rects(&shapes);
            for (label, rect) in &texts {
                assert!(
                    rect.right() <= win_w - 18.0,
                    "library text '{label}' clipped right at {win_w}x{win_h}: rect={rect:?}"
                );
            }
        }
    }
}
