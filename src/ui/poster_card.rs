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

#[allow(dead_code)]
pub const CARD_WIDTH: f32 = 212.0;
#[allow(dead_code)]
pub const CARD_PADDING: f32 = 10.0;
#[allow(dead_code)]
pub const INNER_WIDTH: f32 = 192.0;
#[allow(dead_code)]
pub const POSTER_WIDTH: f32 = 192.0;
#[allow(dead_code)]
pub const POSTER_HEIGHT: f32 = 272.0;
#[allow(dead_code)]
pub const SPACING: f32 = 16.0;
pub const TRENDING_SPACING: f32 = 24.0;
pub const TRENDING_ROW_SPACING: f32 = 26.0;
#[allow(dead_code)]
pub const TITLE_HEIGHT: f32 = 36.0;
pub const DISCOVER_CARD_RADIUS: u8 = 12;
pub const DISCOVER_HOVER_ZOOM_SCALE: f32 = 1.06;
pub const DISCOVER_NARROW_BREAKPOINT: f32 = 980.0;

#[allow(dead_code)]
pub fn grid_columns(available_width: f32) -> usize {
    let available = (available_width - 32.0).max(CARD_WIDTH);
    ((available + SPACING) / (CARD_WIDTH + SPACING))
        .floor()
        .max(1.0) as usize
}

/// Computes `(columns, card_width, use_horizontal_strip)` for the Trending / Discover grid.
/// Uses a responsive 6-column layout with `24.0` px spacing on standard viewports and switches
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

#[allow(dead_code)]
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

#[allow(dead_code)]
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

#[allow(dead_code)]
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

#[allow(dead_code)]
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

#[allow(dead_code)]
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

#[allow(dead_code)]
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
#[allow(dead_code, clippy::too_many_arguments)]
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

#[derive(Debug, Clone, PartialEq)]
pub struct WatchingProgressBadge {
    pub label: String,         // e.g. "S4:E13"
    pub progress: Option<f32>, // 0.0..=1.0 season progress when total episodes are known
}

pub struct DeferredDiscoverCard<'a> {
    pub id_salt: String,
    pub base_rect: Rect,
    pub item: &'a MediaItem,
    pub hover_t: f32,
    pub this_active: bool,
    pub watching_badge: Option<WatchingProgressBadge>,
}

struct NotchedCardGeometry {
    notch_w: f32,
    notch_h: f32,
    r_card: f32,
    r_left: f32,
    r_in: f32,
    r_top: f32,
}

impl NotchedCardGeometry {
    fn compute(w: f32, h: f32, scale: f32, label_size: egui::Vec2) -> Self {
        let pad_x = 10.0 * scale;
        let pad_y = 5.0 * scale;
        let r_card = (DISCOVER_CARD_RADIUS as f32 * scale).min(w * 0.25).min(h * 0.25);
        let notch_h = (label_size.y + pad_y * 2.0).clamp(24.0 * scale, 32.0 * scale);
        let r_left = (10.0 * scale).min(notch_h * 0.45);
        let r_in = (8.0 * scale).min(notch_h * 0.4);
        let r_top = (8.0 * scale).min(notch_h * 0.4);
        let notch_w = (label_size.x + pad_x * 2.0)
            .clamp(52.0 * scale, (w - r_card - r_top - 8.0 * scale).max(40.0 * scale));
        Self {
            notch_w,
            notch_h,
            r_card,
            r_left,
            r_in,
            r_top,
        }
    }

    fn y_bot(&self, x: f32, w: f32, h: f32) -> f32 {
        let r = self.r_card;
        if x < r {
            let dx = (r - x).clamp(0.0, r);
            h - r + (r * r - dx * dx).max(0.0).sqrt()
        } else if x > w - r {
            let dx = (x - (w - r)).clamp(0.0, r);
            h - r + (r * r - dx * dx).max(0.0).sqrt()
        } else {
            h
        }
    }

    fn y_top_left(&self, x: f32) -> f32 {
        if x < self.r_left {
            let dx = (self.r_left - x).clamp(0.0, self.r_left);
            self.notch_h + self.r_left - (self.r_left * self.r_left - dx * dx).max(0.0).sqrt()
        } else if x > self.notch_w - self.r_in {
            let dx = (x - (self.notch_w - self.r_in)).clamp(0.0, self.r_in);
            self.notch_h - self.r_in + (self.r_in * self.r_in - dx * dx).max(0.0).sqrt()
        } else {
            self.notch_h
        }
    }

    fn y_top_right(&self, x: f32, w: f32) -> f32 {
        if x < self.notch_w + self.r_top {
            let dx = (self.notch_w + self.r_top - x).clamp(0.0, self.r_top);
            self.r_top - (self.r_top * self.r_top - dx * dx).max(0.0).sqrt()
        } else if x > w - self.r_card {
            let dx = (x - (w - self.r_card)).clamp(0.0, self.r_card);
            self.r_card - (self.r_card * self.r_card - dx * dx).max(0.0).sqrt()
        } else {
            0.0
        }
    }

    fn outline_points(&self, origin: Pos2, w: f32, h: f32) -> Vec<Pos2> {
        let arc_samples = 8usize;
        let mut pts = Vec::with_capacity(arc_samples * 6 + 6);
        let push_arc = |pts: &mut Vec<Pos2>, cx: f32, cy: f32, r: f32, a0: f32, a1: f32| {
            for i in 0..=arc_samples {
                let t = i as f32 / arc_samples as f32;
                let a = a0 + (a1 - a0) * t;
                pts.push(Pos2::new(origin.x + cx + r * a.cos(), origin.y + cy + r * a.sin()));
            }
        };

        // Top-right corner
        push_arc(
            &mut pts,
            w - self.r_card,
            self.r_card,
            self.r_card,
            -std::f32::consts::FRAC_PI_2,
            0.0,
        );
        // Bottom-right corner
        push_arc(
            &mut pts,
            w - self.r_card,
            h - self.r_card,
            self.r_card,
            0.0,
            std::f32::consts::FRAC_PI_2,
        );
        // Bottom-left corner
        push_arc(
            &mut pts,
            self.r_card,
            h - self.r_card,
            self.r_card,
            std::f32::consts::FRAC_PI_2,
            std::f32::consts::PI,
        );
        // Left convex corner below notch
        push_arc(
            &mut pts,
            self.r_left,
            self.notch_h + self.r_left,
            self.r_left,
            std::f32::consts::PI,
            3.0 * std::f32::consts::FRAC_PI_2,
        );
        // Concave inner fillet at bottom-right of notch (curves smoothly right-and-up)
        push_arc(
            &mut pts,
            self.notch_w - self.r_in,
            self.notch_h - self.r_in,
            self.r_in,
            std::f32::consts::FRAC_PI_2,
            0.0,
        );
        // Top convex corner where vertical notch wall meets top edge
        push_arc(
            &mut pts,
            self.notch_w + self.r_top,
            self.r_top,
            self.r_top,
            std::f32::consts::PI,
            3.0 * std::f32::consts::FRAC_PI_2,
        );

        pts
    }
}

fn push_arc_xs(xs: &mut Vec<f32>, start: f32, end: f32, min_x: f32, max_x: f32) {
    let samples = 8usize;
    for i in 0..=samples {
        let t = i as f32 / samples as f32;
        let x = start + (end - start) * t;
        if x >= min_x && x <= max_x {
            xs.push(x);
        }
    }
}

fn sort_dedup_xs(xs: &mut Vec<f32>) {
    xs.sort_by(|a, b| a.total_cmp(b));
    xs.dedup_by(|a, b| (*a - *b).abs() < 0.05);
}

fn append_vertical_strip(
    mesh: &mut egui::Mesh,
    origin: Pos2,
    w: f32,
    h: f32,
    xs: &[f32],
    y_top_fn: impl Fn(f32) -> f32,
    y_bot_fn: impl Fn(f32) -> f32,
    color: Color32,
    textured: bool,
) {
    if xs.len() < 2 {
        return;
    }
    let base_idx = mesh.vertices.len() as u32;
    for &x in xs {
        let yt = y_top_fn(x);
        let yb = y_bot_fn(x).max(yt);
        let pt = Pos2::new(origin.x + x, origin.y + yt);
        let pb = Pos2::new(origin.x + x, origin.y + yb);
        if textured {
            let u = (x / w).clamp(0.0, 1.0);
            let vt = (yt / h).clamp(0.0, 1.0);
            let vb = (yb / h).clamp(0.0, 1.0);
            mesh.vertices.push(egui::epaint::Vertex {
                pos: pt,
                uv: Pos2::new(u, vt),
                color,
            });
            mesh.vertices.push(egui::epaint::Vertex {
                pos: pb,
                uv: Pos2::new(u, vb),
                color,
            });
        } else {
            mesh.colored_vertex(pt, color);
            mesh.colored_vertex(pb, color);
        }
    }
    for i in 0..(xs.len() as u32 - 1) {
        let t0 = base_idx + i * 2;
        let b0 = t0 + 1;
        let t1 = t0 + 2;
        let b1 = t0 + 3;
        mesh.add_triangle(t0, b0, t1);
        mesh.add_triangle(t1, b0, b1);
    }
}

fn build_notched_card_meshes(
    draw_rect: Rect,
    geom: &NotchedCardGeometry,
    color: Color32,
    texture_id: Option<egui::TextureId>,
) -> egui::Mesh {
    let w = draw_rect.width();
    let h = draw_rect.height();
    let origin = draw_rect.min;
    let textured = texture_id.is_some();

    let mut mesh = match texture_id {
        Some(tid) => egui::Mesh::with_texture(tid),
        None => egui::Mesh::default(),
    };

    // Left strip: [0.0, notch_w]
    let mut left_xs = vec![0.0, geom.notch_w];
    push_arc_xs(&mut left_xs, 0.0, geom.r_left, 0.0, geom.notch_w);
    push_arc_xs(
        &mut left_xs,
        geom.notch_w - geom.r_in,
        geom.notch_w,
        0.0,
        geom.notch_w,
    );
    push_arc_xs(&mut left_xs, 0.0, geom.r_card, 0.0, geom.notch_w);
    sort_dedup_xs(&mut left_xs);

    append_vertical_strip(
        &mut mesh,
        origin,
        w,
        h,
        &left_xs,
        |x| geom.y_top_left(x),
        |x| geom.y_bot(x, w, h),
        color,
        textured,
    );

    // Right strip: [notch_w, w]
    let mut right_xs = vec![geom.notch_w, w];
    push_arc_xs(
        &mut right_xs,
        geom.notch_w,
        geom.notch_w + geom.r_top,
        geom.notch_w,
        w,
    );
    push_arc_xs(&mut right_xs, w - geom.r_card, w, geom.notch_w, w);
    sort_dedup_xs(&mut right_xs);

    append_vertical_strip(
        &mut mesh,
        origin,
        w,
        h,
        &right_xs,
        |x| geom.y_top_right(x, w),
        |x| geom.y_bot(x, w, h),
        color,
        textured,
    );

    mesh
}

fn build_bottom_progress_ribbon_mesh(
    draw_rect: Rect,
    geom: &NotchedCardGeometry,
    bar_h: f32,
    fill_frac: f32,
    color: Color32,
) -> Option<egui::Mesh> {
    let frac = fill_frac.clamp(0.0, 1.0);
    if frac <= 0.0 {
        return None;
    }
    let w = draw_rect.width();
    let h = draw_rect.height();
    let bar_top = (h - bar_h).max(0.0);
    let r = geom.r_card;
    let dy = (bar_top - (h - r)).clamp(0.0, r);
    let inset = if r > 0.0 {
        r - (r * r - dy * dy).max(0.0).sqrt()
    } else {
        0.0
    };
    let x_start = inset;
    let x_max = (w - inset).max(x_start);
    let x_end = (w * frac).min(x_max);
    if x_end <= x_start + 0.25 {
        return None;
    }

    let mut xs = vec![x_start, x_end];
    push_arc_xs(&mut xs, x_start, r, x_start, x_end);
    push_arc_xs(&mut xs, w - r, x_max, x_start, x_end);
    sort_dedup_xs(&mut xs);

    let mut mesh = egui::Mesh::default();
    append_vertical_strip(
        &mut mesh,
        draw_rect.min,
        w,
        h,
        &xs,
        |_| bar_top,
        |x| geom.y_bot(x, w, h),
        color,
        false,
    );
    Some(mesh)
}

#[allow(clippy::too_many_arguments)]
pub fn paint_discover_poster_card_visual(
    ui: &mut egui::Ui,
    id_salt: &str,
    base_rect: Rect,
    item: &MediaItem,
    hover_t: f32,
    this_active: bool,
    image_cache: &mut ImageCache,
    runtime: &tokio::runtime::Runtime,
    tx: &mpsc::Sender<AppEvent>,
) {
    paint_discover_poster_card_visual_with_badge(
        ui,
        id_salt,
        base_rect,
        item,
        hover_t,
        this_active,
        None,
        image_cache,
        runtime,
        tx,
    );
}

#[allow(clippy::too_many_arguments)]
pub fn paint_discover_poster_card_visual_with_badge(
    ui: &mut egui::Ui,
    _id_salt: &str,
    base_rect: Rect,
    item: &MediaItem,
    hover_t: f32,
    this_active: bool,
    watching_badge: Option<&WatchingProgressBadge>,
    image_cache: &mut ImageCache,
    runtime: &tokio::runtime::Runtime,
    tx: &mpsc::Sender<AppEvent>,
) {
    let eased = theme::ease_out_cubic(hover_t);
    let scale = 1.0 + (DISCOVER_HOVER_ZOOM_SCALE - 1.0) * eased;
    let draw_rect = Rect::from_center_size(base_rect.center(), base_rect.size() * scale);
    let scaled_radius = (DISCOVER_CARD_RADIUS as f32 * scale).round() as u8;
    let rounding = CornerRadius::same(scaled_radius);
    let base_w = base_rect.width();
    let base_h = base_rect.height();
    let draw_w = draw_rect.width();
    let draw_h = draw_rect.height();

    // Prepare notched cutout geometry when a Watching episodic badge is present
    let badge_layout = watching_badge.map(|badge| {
        let badge_font = egui::FontId::new(
            (base_w * 0.068).clamp(11.0, 13.0) * scale,
            egui::FontFamily::Proportional,
        );
        let badge_color = Color32::from_rgb(0xF1, 0xF5, 0xF9);
        let galley = ui
            .painter()
            .layout_no_wrap(badge.label.clone(), badge_font, badge_color);
        let geom = NotchedCardGeometry::compute(draw_w, draw_h, scale, galley.size());
        (badge, galley, geom)
    });

    // Soft elevation drop shadow behind zoomed card
    if eased > 0.01 {
        if let Some((_, _, ref geom)) = badge_layout {
            let shadow_rect = draw_rect.translate(vec2(0.0, 6.0 * eased));
            let shadow_color =
                Color32::from_rgba_unmultiplied(0, 0, 0, (110.0 * eased).round() as u8);
            let shadow_mesh = build_notched_card_meshes(shadow_rect, geom, shadow_color, None);
            ui.painter().add(egui::Shape::mesh(shadow_mesh));
        } else {
            let shadow = egui::epaint::Shadow {
                offset: [0, (10.0 * eased).round() as i8],
                blur: (24.0 * eased).round() as u8,
                spread: 0,
                color: Color32::from_rgba_unmultiplied(0, 0, 0, (175.0 * eased).round() as u8),
            };
            ui.painter()
                .add(egui::Shape::Rect(shadow.as_shape(draw_rect, rounding)));
        }
    }

    // Poster artwork (true cutout mesh when notched; standard rounded rect otherwise)
    if let Some((badge, _, ref geom)) = badge_layout {
        let tex_id =
            image_cache.get_or_request(ui.ctx(), "w342", &item.poster_path, runtime, tx);
        if let Some(tid) = tex_id {
            let art_mesh = build_notched_card_meshes(draw_rect, geom, Color32::WHITE, Some(tid));
            ui.painter().add(egui::Shape::mesh(art_mesh));
        } else {
            let bg_mesh = build_notched_card_meshes(
                draw_rect,
                geom,
                Color32::from_rgb(0x16, 0x1C, 0x29),
                None,
            );
            ui.painter().add(egui::Shape::mesh(bg_mesh));
            let placeholder_text = if item.poster_path.is_empty() {
                "No Poster"
            } else {
                "Loading..."
            };
            ui.painter().text(
                Pos2::new(
                    draw_rect.center().x,
                    draw_rect.center().y + geom.notch_h * 0.35,
                ),
                egui::Align2::CENTER_CENTER,
                placeholder_text,
                egui::FontId::proportional(12.5 * scale),
                theme::TEXT_MUTED,
            );
        }

        // Slim corner-clipped bottom season progress bar
        if let Some(raw_frac) = badge.progress {
            let bar_h = (3.5 * scale).max(3.0);
            if let Some(track_mesh) = build_bottom_progress_ribbon_mesh(
                draw_rect,
                geom,
                bar_h,
                1.0,
                Color32::from_rgba_unmultiplied(255, 255, 255, 64),
            ) {
                ui.painter().add(egui::Shape::mesh(track_mesh));
            }
            if let Some(fill_mesh) = build_bottom_progress_ribbon_mesh(
                draw_rect,
                geom,
                bar_h,
                raw_frac,
                Color32::from_rgba_unmultiplied(244, 246, 250, 238),
            ) {
                ui.painter().add(egui::Shape::mesh(fill_mesh));
            }
        }
    } else {
        paint_poster_artwork(
            ui,
            draw_rect,
            &item.poster_path,
            rounding,
            image_cache,
            runtime,
            tx,
        );
    }

    if hover_t > 0.01 {
        let overlay_painter = ui.painter().with_clip_rect(draw_rect.intersect(ui.clip_rect()));

        // 1. Dark translucent scrim (matches cutout silhouette when notched)
        let scrim_color = Color32::from_rgba_unmultiplied(10, 12, 16, (168.0 * eased) as u8);
        if let Some((_, _, ref geom)) = badge_layout {
            let scrim_mesh = build_notched_card_meshes(draw_rect, geom, scrim_color, None);
            overlay_painter.add(egui::Shape::mesh(scrim_mesh));
        } else {
            overlay_painter.rect_filled(draw_rect, rounding, scrim_color);
        }

        // 2. Centered white circular play button (scaled with card)
        let play_r = (base_w * 0.135).clamp(20.0, 26.0) * scale;
        let play_center =
            Pos2::new(draw_rect.center().x, draw_rect.center().y - (base_h * 0.07) * scale);
        overlay_painter.circle_filled(
            play_center,
            play_r,
            Color32::from_rgba_unmultiplied(255, 255, 255, (250.0 * hover_t) as u8),
        );
        let tri_center_x = play_center.x + play_r * 0.08;
        let tri_half_h = play_r * 0.42;
        let tri_w = play_r * 0.72;
        let tri_left_x = tri_center_x - tri_w * 0.5;
        let tri_right_x = tri_center_x + tri_w * 0.5;
        let triangle = vec![
            Pos2::new(tri_left_x, play_center.y - tri_half_h),
            Pos2::new(tri_right_x, play_center.y),
            Pos2::new(tri_left_x, play_center.y + tri_half_h),
        ];
        overlay_painter.add(egui::Shape::convex_polygon(
            triangle,
            Color32::from_rgba_unmultiplied(11, 13, 18, (255.0 * hover_t) as u8),
            Stroke::NONE,
        ));

        // 3. Uppercase bold title (directly below play circle, up to 2 lines with ellipsis, scaled)
        let pad_x = 12.0_f32 * scale;
        let text_max_w = (draw_rect.width() - pad_x * 2.0).max(80.0);
        let upper_title = item.title.trim().to_uppercase();
        let title_font = egui::FontId::new(
            (base_w * 0.078).clamp(12.5, 14.5) * scale,
            egui::FontFamily::Proportional,
        );
        let title_color = Color32::from_rgba_unmultiplied(255, 255, 255, (255.0 * hover_t) as u8);
        let mut title_job = egui::text::LayoutJob {
            halign: Align::Center,
            wrap: egui::text::TextWrapping {
                max_width: text_max_w,
                max_rows: 2,
                break_anywhere: false,
                overflow_character: Some('…'),
            },
            ..Default::default()
        };
        title_job.append(
            &upper_title,
            0.0,
            egui::TextFormat {
                font_id: title_font,
                color: title_color,
                ..Default::default()
            },
        );
        let title_galley = overlay_painter.layout_job(title_job);
        let title_top_y = play_center.y + play_r + 14.0 * scale;
        let title_bottom_y = title_top_y + title_galley.size().y;
        overlay_painter.galley(
            Pos2::new(draw_rect.center().x, title_top_y),
            title_galley,
            Color32::WHITE,
        );

        // 4. Release year + gold star rating line (directly below title, scaled)
        let year = item.release_year.trim();
        let rating = item.primary_rating().map(|(_, r)| r).filter(|&r| r > 0.0);
        if !year.is_empty() || rating.is_some() {
            let meta_font = egui::FontId::new(
                (base_w * 0.068).clamp(11.5, 13.0) * scale,
                egui::FontFamily::Proportional,
            );
            let mut meta_job = egui::text::LayoutJob {
                halign: Align::Center,
                ..Default::default()
            };
            let year_color =
                Color32::from_rgba_unmultiplied(0xE5, 0xE7, 0xEB, (255.0 * hover_t) as u8);
            let gold_color = Color32::from_rgba_unmultiplied(
                theme::GOLD_RATING.r(),
                theme::GOLD_RATING.g(),
                theme::GOLD_RATING.b(),
                (255.0 * hover_t) as u8,
            );
            let score_color =
                Color32::from_rgba_unmultiplied(0xF8, 0xFA, 0xFC, (255.0 * hover_t) as u8);

            if !year.is_empty() {
                meta_job.append(
                    year,
                    0.0,
                    egui::TextFormat {
                        font_id: meta_font.clone(),
                        color: year_color,
                        ..Default::default()
                    },
                );
            }
            if !year.is_empty() && rating.is_some() {
                meta_job.append(
                    "   ",
                    0.0,
                    egui::TextFormat {
                        font_id: meta_font.clone(),
                        color: year_color,
                        ..Default::default()
                    },
                );
            }
            if let Some(r) = rating {
                meta_job.append(
                    "★ ",
                    0.0,
                    egui::TextFormat {
                        font_id: meta_font.clone(),
                        color: gold_color,
                        ..Default::default()
                    },
                );
                meta_job.append(
                    &format!("{r:.1}"),
                    0.0,
                    egui::TextFormat {
                        font_id: meta_font,
                        color: score_color,
                        ..Default::default()
                    },
                );
            }

            let meta_galley = overlay_painter.layout_job(meta_job);
            let meta_top_y = title_bottom_y + 6.0 * scale;
            overlay_painter.galley(
                Pos2::new(draw_rect.center().x, meta_top_y),
                meta_galley,
                Color32::WHITE,
            );
        }

        // Outer soft gold glow scaled by eased hover progress (for standard rounded cards)
        if badge_layout.is_none() {
            ui.painter().rect_stroke(
                draw_rect,
                rounding,
                Stroke::new(
                    2.0,
                    Color32::from_rgba_unmultiplied(
                        0xE8,
                        0xB0,
                        0x4B,
                        (36.0 * eased).round() as u8,
                    ),
                ),
                StrokeKind::Outside,
            );
        }
    }

    // 5. Subtle border (interpolated resting -> hovered)
    let border_color = if this_active || eased > 0.01 {
        let rest_b = theme::BORDER_CARD;
        let hov_b = theme::BORDER_HOVER;
        let lerp_u8 = |a: u8, b: u8, t: f32| -> u8 {
            (a as f32 + (b as f32 - a as f32) * t)
                .round()
                .clamp(0.0, 255.0) as u8
        };
        Color32::from_rgba_unmultiplied(
            lerp_u8(rest_b.r(), hov_b.r(), eased),
            lerp_u8(rest_b.g(), hov_b.g(), eased),
            lerp_u8(rest_b.b(), hov_b.b(), eased),
            lerp_u8(rest_b.a(), hov_b.a(), eased),
        )
    } else {
        theme::BORDER_CARD
    };

    if let Some((_, galley, geom)) = badge_layout {
        let outline = geom.outline_points(draw_rect.min, draw_w, draw_h);
        if hover_t > 0.01 {
            ui.painter().add(egui::Shape::closed_line(
                outline.clone(),
                Stroke::new(
                    2.5,
                    Color32::from_rgba_unmultiplied(
                        0xE8,
                        0xB0,
                        0x4B,
                        (36.0 * eased).round() as u8,
                    ),
                ),
            ));
        }
        ui.painter()
            .add(egui::Shape::closed_line(outline, Stroke::new(1.0, border_color)));

        // Badge label centered inside the top-left cutout notch
        let notch_box = Rect::from_min_max(
            draw_rect.min,
            Pos2::new(
                draw_rect.left() + geom.notch_w - geom.r_in * 0.25,
                draw_rect.top() + geom.notch_h,
            ),
        );
        let text_pos = Pos2::new(
            notch_box.center().x - galley.size().x * 0.5,
            notch_box.center().y - galley.size().y * 0.5,
        );
        ui.painter()
            .galley(text_pos, galley, Color32::from_rgb(0xF1, 0xF5, 0xF9));
    } else {
        ui.painter().rect_stroke(
            draw_rect,
            rounding,
            Stroke::new(1.0, border_color),
            StrokeKind::Inside,
        );
    }
}

#[allow(clippy::too_many_arguments)]
pub fn layout_discover_poster_card<'a>(
    ui: &mut egui::Ui,
    id_salt: &str,
    card_width: f32,
    item: &'a MediaItem,
    saved_status: Option<WatchStatus>,
    saved_priority: WatchPriority,
    hovered_card_id: &mut Option<String>,
    image_cache: &mut ImageCache,
    runtime: &tokio::runtime::Runtime,
    tx: &mpsc::Sender<AppEvent>,
) -> (Option<PosterCardAction>, Option<DeferredDiscoverCard<'a>>) {
    layout_discover_poster_card_with_badge(
        ui,
        id_salt,
        card_width,
        item,
        saved_status,
        saved_priority,
        None,
        hovered_card_id,
        image_cache,
        runtime,
        tx,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn layout_discover_poster_card_with_badge<'a>(
    ui: &mut egui::Ui,
    id_salt: &str,
    card_width: f32,
    item: &'a MediaItem,
    _saved_status: Option<WatchStatus>,
    _saved_priority: WatchPriority,
    watching_badge: Option<WatchingProgressBadge>,
    hovered_card_id: &mut Option<String>,
    image_cache: &mut ImageCache,
    runtime: &tokio::runtime::Runtime,
    tx: &mpsc::Sender<AppEvent>,
) -> (Option<PosterCardAction>, Option<DeferredDiscoverCard<'a>>) {
    let mut action: Option<PosterCardAction> = None;
    let item_key = item.unique_key();
    let poster_h = (card_width * 1.5).round();

    // Allocate exact unscaled 2:3 slot; all hit-testing uses base_rect so edges never oscillate
    let (base_rect, poster_resp) =
        ui.allocate_exact_size(vec2(card_width, poster_h), Sense::click());

    if poster_resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let this_active =
        ui.rect_contains_pointer(base_rect) || poster_resp.hovered() || poster_resp.has_focus();

    if this_active {
        *hovered_card_id = Some(item_key);
    } else if hovered_card_id.as_deref() == Some(item_key.as_str()) {
        *hovered_card_id = None;
    }

    let hover_t = ui.ctx().animate_bool_with_time(
        ui.make_persistent_id(format!("disc_hover_anim_{id_salt}")),
        this_active,
        0.14,
    );

    if poster_resp.clicked() {
        let eased = theme::ease_out_cubic(hover_t);
        let scale = 1.0 + (DISCOVER_HOVER_ZOOM_SCALE - 1.0) * eased;
        let draw_rect = Rect::from_center_size(base_rect.center(), base_rect.size() * scale);
        crate::ui::details_modal::record_details_origin_rect(ui.ctx(), draw_rect);
        action = Some(PosterCardAction::OpenDetails);
    }

    let deferred = if hover_t > 0.01 {
        Some(DeferredDiscoverCard {
            id_salt: id_salt.to_string(),
            base_rect,
            item,
            hover_t,
            this_active,
            watching_badge,
        })
    } else {
        paint_discover_poster_card_visual_with_badge(
            ui,
            id_salt,
            base_rect,
            item,
            hover_t,
            this_active,
            watching_badge.as_ref(),
            image_cache,
            runtime,
            tx,
        );
        None
    };

    (action, deferred)
}

#[allow(dead_code, clippy::too_many_arguments)]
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
    let (action, deferred) = layout_discover_poster_card(
        ui,
        id_salt,
        card_width,
        item,
        saved_status,
        saved_priority,
        hovered_card_id,
        image_cache,
        runtime,
        tx,
    );
    if let Some(d) = deferred {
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
    action
}

#[allow(dead_code)]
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
        for narrow_w in [760.0_f32, 960.0, 979.0] {
            let (cols_narrow, card_narrow, strip_narrow) = discover_grid_layout(narrow_w);
            assert!(strip_narrow, "expected strip below 980px for width={narrow_w}");
            assert_eq!(cols_narrow, 1);
            assert!(card_narrow >= 140.0);
        }

        for width in [980.0_f32, 1024.0, 1280.0, 1324.0, 1480.0] {
            let (cols, card_w, strip) = discover_grid_layout(width);
            assert!(!strip);
            assert_eq!(cols, 6);
            let total_used = cols as f32 * card_w + (cols - 1) as f32 * TRENDING_SPACING;
            assert!(
                total_used <= width + 0.5,
                "width={width} exceeded by total_used={total_used}"
            );
        }
        assert_eq!(TRENDING_SPACING, 24.0);
        assert_eq!(TRENDING_ROW_SPACING, 26.0);
    }

    #[test]
    fn discover_cards_are_poster_only_at_rest_and_reveal_hover_overlay() {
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
            "A Remarkably Long Web Series Title That Truncates At Two Lines Cleanly",
        );

        let mut short_rect = Rect::NOTHING;
        let mut long_rect = Rect::NOTHING;
        let mut hovered_id: Option<String> = None;
        let mut shapes = Vec::new();

        // 1. Resting state: exact 2:3 poster-only tiles, no title/year/rating/status text
        for step in 0..2 {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1024.0, 680.0))),
                    time: Some(step as f64 * 0.2),
                    ..Default::default()
                },
                |ui| {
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
                },
            );
            shapes = out.shapes;
            out.textures_delta.clear();
        }

        // Exact width and 2:3 height (180 x 270)
        assert!((short_rect.width() - 180.0).abs() < 0.5, "short={short_rect:?}");
        assert!((short_rect.height() - 270.0).abs() < 0.5, "short={short_rect:?}");
        assert!((long_rect.width() - 180.0).abs() < 0.5, "long={long_rect:?}");
        assert!((long_rect.height() - 270.0).abs() < 0.5, "long={long_rect:?}");

        let resting_texts = collect_text_rects(&shapes);
        assert!(!resting_texts.iter().any(|(t, _)| t.to_uppercase().contains("DUNE")));
        assert!(!resting_texts.iter().any(|(t, _)| t.contains("2026")));
        assert!(!resting_texts.iter().any(|(t, _)| t.contains("★")));
        assert!(!resting_texts.iter().any(|(t, _)| t == "Watching"));
        assert!(!resting_texts.iter().any(|(t, _)| t == "+ Add to Library"));

        // 2. Hover short card and advance RawInput::time past 0.14s animation duration
        let hover_pos = short_rect.center();
        let mut hover_rect = Rect::NOTHING;
        let mut hover_shapes = Vec::new();
        for t in [1.0_f64, 1.25] {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1024.0, 680.0))),
                    time: Some(t),
                    events: vec![egui::Event::PointerMoved(hover_pos)],
                    ..Default::default()
                },
                |ui| {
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
                        hover_rect = r1.response.rect;
                    });
                },
            );
            hover_shapes = out.shapes;
            out.textures_delta.clear();
        }

        // Zero layout shift on hover (slot stays exactly 180 x 270)
        assert!((hover_rect.width() - 180.0).abs() < 0.5);
        assert!((hover_rect.height() - 270.0).abs() < 0.5);
        assert_eq!(hovered_id.as_deref(), Some(short_item.unique_key().as_str()));

        // Painted card rect scales to ~1.06x centered on base_rect.center()
        let expected_zoom_w = 180.0 * DISCOVER_HOVER_ZOOM_SCALE;
        let expected_zoom_h = 270.0 * DISCOVER_HOVER_ZOOM_SCALE;
        let mut zoomed_rect: Option<Rect> = None;
        fn find_largest_rect(s: &egui::Shape, best: &mut Option<Rect>) {
            match s {
                egui::Shape::Rect(rs)
                    if rs.fill == Color32::from_rgb(0x16, 0x1C, 0x29)
                        && rs.rect.width() > 185.0
                        && rs.rect.width() < 210.0 =>
                {
                    if best.map_or(true, |b| rs.rect.area() > b.area()) {
                        *best = Some(rs.rect);
                    }
                }
                egui::Shape::Vec(v) => {
                    for ch in v {
                        find_largest_rect(ch, best);
                    }
                }
                _ => {}
            }
        }
        for cs in &hover_shapes {
            find_largest_rect(&cs.shape, &mut zoomed_rect);
        }
        let zrect = zoomed_rect.expect("expected zoomed ~1.06x painted rect on hover");
        assert!(
            (zrect.width() - expected_zoom_w).abs() < 1.0
                && (zrect.height() - expected_zoom_h).abs() < 1.0,
            "zoomed rect {zrect:?} != expected {expected_zoom_w}x{expected_zoom_h}"
        );
        assert!(
            (zrect.center().x - hover_rect.center().x).abs() < 0.5
                && (zrect.center().y - hover_rect.center().y).abs() < 0.5,
            "zoomed rect center {:?} != base center {:?}",
            zrect.center(),
            hover_rect.center()
        );

        let hover_texts = collect_text_rects(&hover_shapes);
        assert!(hover_texts.iter().any(|(t, _)| t == "DUNE"));
        assert!(hover_texts.iter().any(|(t, _)| t.contains("2026")));
        assert!(hover_texts.iter().any(|(t, _)| t.contains("★ 8.4")));

        // Verify white play circle is painted (Color32 stores premultiplied RGBA, so alpha=250 -> RGB=250)
        let has_play_circle = hover_shapes.iter().any(|cs| {
            fn find_circle(s: &egui::Shape) -> bool {
                match s {
                    egui::Shape::Circle(c) => {
                        c.fill.r() >= 240 && c.fill.g() >= 240 && c.fill.b() >= 240 && c.radius >= 20.0
                    }
                    egui::Shape::Vec(v) => v.iter().any(find_circle),
                    _ => false,
                }
            }
            find_circle(&cs.shape)
        });
        assert!(has_play_circle, "expected white circular play button on hover");

        // 3. Clicking hovered card returns OpenDetails and records zoomed draw_rect as origin
        let mut clicked_action: Option<PosterCardAction> = None;
        for (idx, pressed) in [true, false].into_iter().enumerate() {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1024.0, 680.0))),
                    time: Some(1.3 + idx as f64 * 0.05),
                    events: vec![
                        egui::Event::PointerMoved(hover_pos),
                        egui::Event::PointerButton {
                            pos: hover_pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ui| {
                    ui.horizontal_top(|ui| {
                        ui.scope(|ui| {
                            if let Some(act) = draw_discover_poster_card(
                                ui,
                                "d1",
                                180.0,
                                &short_item,
                                None,
                                &mut hovered_id,
                                &mut cache,
                                &rt,
                                &tx,
                            ) {
                                clicked_action = Some(act);
                            }
                        });
                    });
                },
            );
            out.textures_delta.clear();
        }
        assert!(matches!(clicked_action, Some(PosterCardAction::OpenDetails)));
        let recorded_origin = crate::ui::details_modal::take_details_origin_rect(&ctx)
            .expect("expected zoomed draw_rect recorded as details origin");
        assert!(
            (recorded_origin.width() - expected_zoom_w).abs() < 1.0
                && (recorded_origin.height() - expected_zoom_h).abs() < 1.0,
            "origin rect {recorded_origin:?} != zoomed {expected_zoom_w}x{expected_zoom_h}"
        );

        // 4. Long title truncates to 2 lines with ellipsis on hover
        let mut long_hover_shapes = Vec::new();
        for t in [2.0_f64, 2.25] {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1024.0, 680.0))),
                    time: Some(t),
                    events: vec![egui::Event::PointerMoved(Pos2::new(90.0, 135.0))],
                    ..Default::default()
                },
                |ui| {
                    draw_discover_poster_card(
                        ui,
                        "d2_long",
                        180.0,
                        &long_item,
                        Some(WatchStatus::Watching),
                        &mut hovered_id,
                        &mut cache,
                        &rt,
                        &tx,
                    );
                },
            );
            long_hover_shapes = out.shapes;
            out.textures_delta.clear();
        }
        let long_texts = collect_text_rects(&long_hover_shapes);
        assert!(
            long_texts.iter().any(|(t, _)| t.contains("A REMARKABLY LONG")),
            "expected uppercase long title on hover: {long_texts:?}"
        );
        let has_ellipsis_row = long_hover_shapes.iter().any(|cs| {
            fn check_galley(s: &egui::Shape) -> bool {
                match s {
                    egui::Shape::Text(ts) => ts.galley.rows.len() <= 2 && ts.galley.elided,
                    egui::Shape::Vec(v) => v.iter().any(check_galley),
                    _ => false,
                }
            }
            check_galley(&cs.shape)
        });
        assert!(has_ellipsis_row, "expected long hover title to elide at <= 2 rows");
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
                                recommendation_shelves: &[],
                                hero_index: &mut hero_index,
                                hovered_card_id: &mut hovered_card_id,
                                page: 1,
                                total_pages: 1,
                                is_loading: false,
                                is_loading_more: false,
                                error_message: None,
                                library_statuses: &statuses,
                                resolved_hero_backdrops: &Default::default(),
                            },
                            &mut cache,
                            &rt,
                            &tx,
                        );
                    });
            });

            for cs in &shapes {
                fn walk_visible(
                    shape: &egui::Shape,
                    clip: Rect,
                    win_w: f32,
                    win_h: f32,
                ) {
                    match shape {
                        egui::Shape::Vec(children) => {
                            for ch in children {
                                walk_visible(ch, clip, win_w, win_h);
                            }
                        }
                        egui::Shape::Text(ts) if !ts.galley.text().is_empty() => {
                            let visible = Rect::from_min_size(ts.pos, ts.galley.size()).intersect(clip);
                            if visible.is_positive() {
                                assert!(
                                    visible.right() <= win_w - 8.0,
                                    "text '{}' clipped right at {win_w}x{win_h}: visible={visible:?}",
                                    ts.galley.text()
                                );
                            }
                        }
                        _ => {}
                    }
                }
                walk_visible(&cs.shape, cs.clip_rect, win_w, win_h);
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
