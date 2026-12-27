use crate::models::{MediaCategory, WatchStatus};
use egui::{Color32, CornerRadius, Margin, Stroke, Visuals};

// Noir Gold / Dark Obsidian Showcase Palette
pub const BG_WINDOW: Color32 = Color32::from_rgb(0x08, 0x0A, 0x0F);
pub const BG_ELEVATED: Color32 = Color32::from_rgb(0x12, 0x15, 0x1D);
pub const BG_PANEL: Color32 = BG_ELEVATED;
pub const BG_CARD: Color32 = Color32::from_rgb(0x12, 0x15, 0x1D);
#[allow(dead_code)]
pub const BG_CARD_HOVER: Color32 = Color32::from_rgb(0x19, 0x1D, 0x28);
pub const BG_CW_CARD: Color32 = Color32::from_rgb(0x14, 0x18, 0x22);
pub const BG_CW_CARD_HOVER: Color32 = Color32::from_rgb(0x1C, 0x21, 0x2E);
pub const BG_INPUT: Color32 = Color32::from_rgb(0x0C, 0x0F, 0x16);

// Liquid Glass / Frosted Obsidian Glassmorphism Constants
pub const FROST_GLASS_FILL: Color32 = Color32::from_rgba_premultiplied(5, 7, 9, 88);
pub const FROST_GLASS_FILL_HOVER: Color32 = Color32::from_rgba_premultiplied(10, 13, 19, 118);
pub const FROST_GLASS_STROKE: Color32 = Color32::from_rgba_premultiplied(42, 42, 42, 42);
#[allow(dead_code)]
pub const FROST_CTRL_STROKE: Color32 = Color32::from_rgba_premultiplied(40, 40, 40, 40);
pub const FROST_SHEEN_TOP: Color32 = Color32::from_rgba_premultiplied(12, 12, 12, 12);
pub const FROST_SHEEN_BOTTOM: Color32 = Color32::from_rgba_premultiplied(13, 10, 4, 14);
pub const FROST_ACTIVE_PILL_FILL: Color32 = Color32::from_rgba_premultiplied(38, 29, 12, 42);
pub const FROST_ACTIVE_PILL_STROKE: Color32 = Color32::from_rgba_premultiplied(133, 107, 57, 140);
pub const KEYCAP_FILL: Color32 = Color32::from_rgba_premultiplied(18, 18, 18, 18);
pub const HERO_SECONDARY_FILL: Color32 = Color32::from_rgba_premultiplied(22, 27, 37, 200);
#[allow(dead_code)]
pub const HERO_SECONDARY_STROKE: Color32 = Color32::from_rgba_premultiplied(45, 45, 45, 45);
#[allow(dead_code)]
pub const RATING_PILL_FILL: Color32 = Color32::from_rgba_premultiplied(13, 17, 24, 215);
#[allow(dead_code)]
pub const RATING_PILL_STROKE: Color32 = Color32::from_rgba_premultiplied(50, 38, 16, 55);

pub const BORDER_CARD: Color32 = Color32::from_rgb(0x23, 0x26, 0x31);
pub const BORDER_CW_CARD: Color32 = Color32::from_rgb(0x29, 0x2D, 0x3A);
pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(0x23, 0x26, 0x31);
pub const BORDER_HOVER: Color32 = Color32::from_rgb(0xE8, 0xB0, 0x4B);

// Brand & Semantic Accents (Noir Gold)
pub const PRIMARY: Color32 = Color32::from_rgb(0xE8, 0xB0, 0x4B);
pub const PRIMARY_HOVER: Color32 = Color32::from_rgb(0xF3, 0xC3, 0x68);
pub const PRIMARY_TEXT: Color32 = Color32::from_rgb(0x0B, 0x0D, 0x12);
#[allow(dead_code)]
pub const GOLD_GLOW_SOFT: Color32 = Color32::from_rgba_premultiplied(31, 23, 10, 34);
pub const GOLD_BORDER_SUBTLE: Color32 = Color32::from_rgba_premultiplied(71, 54, 23, 78);
pub const INDIGO_PROGRESS: Color32 = Color32::from_rgb(0xE8, 0xB0, 0x4B);
pub const GOLD_RATING: Color32 = Color32::from_rgb(0xF5, 0xC4, 0x51);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(0xF8, 0xFA, 0xFC);
pub const TEXT_NAV_INACTIVE: Color32 = Color32::from_rgb(0xE2, 0xE8, 0xF0);
pub const TEXT_HERO_EYEBROW: Color32 = Color32::from_rgb(0xCB, 0xD5, 0xE1);
#[allow(dead_code)]
pub const TEXT_HERO_SYNOPSIS: Color32 = Color32::from_rgb(0xE2, 0xE8, 0xF0);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x9C, 0xA3, 0xAF);
pub const TEXT_DANGER: Color32 = Color32::from_rgb(0xF8, 0x71, 0x71);
pub const TEXT_SUCCESS: Color32 = Color32::from_rgb(0x34, 0xD3, 0x99);
pub const PAUSED_BLUE: Color32 = Color32::from_rgb(0x93, 0xC5, 0xFD);
pub const PAUSED_BG: Color32 = Color32::from_rgb(0x24, 0x38, 0x58);

pub const BADGE_MOVIE_BG: Color32 = Color32::from_rgb(0x1E, 0x3A, 0x8A);
pub const BADGE_MOVIE_FG: Color32 = Color32::from_rgb(0x93, 0xC5, 0xFD);

pub const BADGE_SERIES_BG: Color32 = Color32::from_rgb(0x13, 0x4E, 0x4A);
pub const BADGE_SERIES_FG: Color32 = Color32::from_rgb(0x5E, 0xEA, 0xD4);

pub const BADGE_ANIME_BG: Color32 = Color32::from_rgb(0x83, 0x18, 0x43);
pub const BADGE_ANIME_FG: Color32 = Color32::from_rgb(0xF9, 0xA8, 0xD4);

pub const BRAND_BOLD_FONT_FAMILY: &str = "brand_bold";
const BRAND_BOLD_LOADED_KEY: &str = "cinevault_brand_bold_loaded";

pub fn brand_bold_font_family() -> egui::FontFamily {
    egui::FontFamily::Name(BRAND_BOLD_FONT_FAMILY.into())
}

pub fn has_true_brand_bold_font(ctx: &egui::Context) -> bool {
    ctx.data(|d| {
        d.get_temp::<bool>(egui::Id::unique(BRAND_BOLD_LOADED_KEY))
            .unwrap_or(false)
    })
}

fn load_system_bold_font_bytes() -> Option<&'static [u8]> {
    static FONT_BYTES: std::sync::OnceLock<Option<Vec<u8>>> = std::sync::OnceLock::new();
    FONT_BYTES
        .get_or_init(|| {
            #[cfg(target_os = "windows")]
            {
                const CANDIDATES: [&str; 3] = [
                    r"C:\Windows\Fonts\segoeuib.ttf",
                    r"C:\Windows\Fonts\arialbd.ttf",
                    r"C:\Windows\Fonts\calibrib.ttf",
                ];
                for path in CANDIDATES {
                    if let Ok(bytes) = std::fs::read(path)
                        && !bytes.is_empty()
                    {
                        return Some(bytes);
                    }
                }
            }
            None
        })
        .as_deref()
}

pub fn apply_theme(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let has_bold = if let Some(bytes) = load_system_bold_font_bytes() {
        fonts.font_data.insert(
            BRAND_BOLD_FONT_FAMILY.to_owned(),
            std::sync::Arc::new(egui::FontData::from_static(bytes)),
        );
        let mut family = vec![BRAND_BOLD_FONT_FAMILY.to_owned()];
        if let Some(prop) = fonts.families.get(&egui::FontFamily::Proportional) {
            family.extend(prop.iter().cloned());
        }
        fonts.families.insert(brand_bold_font_family(), family);
        true
    } else {
        let fallback = fonts
            .families
            .get(&egui::FontFamily::Proportional)
            .cloned()
            .unwrap_or_default();
        fonts.families.insert(brand_bold_font_family(), fallback);
        false
    };
    ctx.set_fonts(fonts);
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(BRAND_BOLD_LOADED_KEY), has_bold));

    let mut visuals = Visuals::dark();

    visuals.window_fill = BG_PANEL;
    visuals.panel_fill = BG_WINDOW;
    visuals.extreme_bg_color = BG_INPUT;
    visuals.faint_bg_color = BG_CARD;

    visuals.window_corner_radius = CornerRadius::same(12);
    visuals.window_stroke = Stroke::NONE;
    visuals.menu_corner_radius = CornerRadius::same(10);

    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.noninteractive.weak_bg_fill = BG_CARD;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(8);

    visuals.widgets.inactive.bg_fill = Color32::from_rgb(0x19, 0x1F, 0x2E);
    visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(0x19, 0x1F, 0x2E);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(8);

    visuals.widgets.hovered.bg_fill = Color32::from_rgb(0x22, 0x2A, 0x3D);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x22, 0x2A, 0x3D);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, BORDER_HOVER);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(8);

    visuals.widgets.active.bg_fill = PRIMARY;
    visuals.widgets.active.weak_bg_fill = PRIMARY;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, PRIMARY_HOVER);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, PRIMARY_TEXT);
    visuals.widgets.active.corner_radius = CornerRadius::same(8);

    visuals.selection.bg_fill = PRIMARY.linear_multiply(0.28);
    visuals.selection.stroke = Stroke::new(1.0, PRIMARY);
    visuals.hyperlink_color = Color32::from_rgb(0xF3, 0xC3, 0x68);

    ctx.set_visuals(visuals);

    ctx.style_mut_of(egui::Theme::Dark, |style| {
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(10.0, 6.0);
        style.spacing.window_margin = Margin::same(16);
    });
}

pub fn category_badge_colors(cat: MediaCategory) -> (Color32, Color32, &'static str) {
    match cat {
        MediaCategory::Movies => (BADGE_MOVIE_BG, BADGE_MOVIE_FG, "Movie"),
        MediaCategory::WebSeries => (BADGE_SERIES_BG, BADGE_SERIES_FG, "Web Series"),
        MediaCategory::Anime => (BADGE_ANIME_BG, BADGE_ANIME_FG, "Anime"),
        MediaCategory::All => (BG_CARD, TEXT_MUTED, "All"),
    }
}

#[allow(dead_code)]
pub fn status_accent(status: WatchStatus) -> Color32 {
    match status {
        WatchStatus::Watching => Color32::from_rgb(0x86, 0xEF, 0xAC),
        WatchStatus::Completed => Color32::from_rgb(0x5E, 0xEA, 0xD4),
        WatchStatus::WatchLater => Color32::from_rgb(0x7D, 0xD3, 0xFC),
        WatchStatus::OnHold => Color32::from_rgb(0xFD, 0xBA, 0x74),
        WatchStatus::Dropped => Color32::from_rgb(0xFC, 0xA5, 0xA5),
    }
}

/// Returns `(fill_bg, border_stroke, text_color)` for bottom status pills on grid cards.
#[allow(dead_code)]
pub fn status_pill_colors(status: WatchStatus) -> (Color32, Color32, Color32) {
    match status {
        WatchStatus::Watching => (
            Color32::from_rgb(0x23, 0x4E, 0x42),
            Color32::from_rgb(0x2F, 0x67, 0x57),
            Color32::from_rgb(0x86, 0xEF, 0xAC),
        ),
        WatchStatus::Completed => (
            Color32::from_rgb(0x19, 0x3E, 0x37),
            Color32::from_rgb(0x27, 0x5B, 0x51),
            Color32::from_rgb(0x5E, 0xEA, 0xD4),
        ),
        WatchStatus::WatchLater => (
            Color32::from_rgb(0x1E, 0x33, 0x4D),
            Color32::from_rgb(0x2E, 0x4F, 0x75),
            Color32::from_rgb(0x7D, 0xD3, 0xFC),
        ),
        WatchStatus::OnHold => (
            Color32::from_rgb(0x3E, 0x26, 0x17),
            Color32::from_rgb(0x5E, 0x3B, 0x23),
            Color32::from_rgb(0xFD, 0xBA, 0x74),
        ),
        WatchStatus::Dropped => (
            Color32::from_rgb(0x3D, 0x1C, 0x22),
            Color32::from_rgb(0x5E, 0x2B, 0x34),
            Color32::from_rgb(0xFC, 0xA5, 0xA5),
        ),
    }
}

pub fn draw_badge(ui: &mut egui::Ui, text: &str, bg: Color32, fg: Color32) {
    egui::Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(4))
        .inner_margin(Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new(text)
                    .size(11.0)
                    .strong()
                    .color(fg),
            );
        });
}

pub fn pill_button(
    ui: &mut egui::Ui,
    label: &str,
    selected: bool,
) -> egui::Response {
    let fill = if selected { PRIMARY } else { BG_ELEVATED };
    let stroke_col = if selected { BORDER_HOVER } else { BORDER_SUBTLE };
    let text_col = if selected { PRIMARY_TEXT } else { TEXT_MUTED };

    let btn = egui::Button::new(
        egui::RichText::new(label)
            .size(13.0)
            .strong()
            .color(text_col),
    )
    .fill(fill)
    .stroke(Stroke::new(1.0, stroke_col))
    .corner_radius(CornerRadius::same(16));

    ui.add(btn)
}

fn lerp_color32(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    Color32::from_rgba_premultiplied(
        (a.r() as f32 * inv + b.r() as f32 * t).round() as u8,
        (a.g() as f32 * inv + b.g() as f32 * t).round() as u8,
        (a.b() as f32 * inv + b.b() as f32 * t).round() as u8,
        (a.a() as f32 * inv + b.a() as f32 * t).round() as u8,
    )
}

pub fn liquid_glass_shapes(
    rect: egui::Rect,
    rounding: CornerRadius,
    hovered: bool,
    gold_focus: bool,
) -> Vec<egui::Shape> {
    if rect.width() <= 1.0 || rect.height() <= 1.0 {
        return Vec::new();
    }

    let mut shapes = Vec::with_capacity(5);

    // 1. Soft rounded drop shadow
    let shadow = egui::epaint::Shadow {
        offset: [0, 4],
        blur: 14,
        spread: 0,
        color: Color32::from_rgba_unmultiplied(0, 0, 0, 72),
    };
    shapes.push(egui::Shape::Rect(shadow.as_shape(rect, rounding)));

    // 2. Translucent base fill
    let base_fill = if hovered {
        FROST_GLASS_FILL_HOVER
    } else {
        FROST_GLASS_FILL
    };
    shapes.push(egui::Shape::rect_filled(rect, rounding, base_fill));

    // 3. Rounded-contour vertical specular sheen mesh (follows exact CornerRadius perimeter)
    let h = rect.height();
    let r = (rounding.nw as f32)
        .min(rect.width() * 0.5)
        .min(h * 0.5);
    if h > 2.0 && rect.width() > 2.0 {
        let mid_col = Color32::from_rgba_unmultiplied(255, 255, 255, 5);
        let mut ys = Vec::with_capacity(17);
        if r > 0.5 {
            for i in 0..=6 {
                ys.push(rect.top() + r * (i as f32 / 6.0));
            }
            ys.push(rect.top() + h * 0.52);
            for i in 0..=6 {
                ys.push(rect.bottom() - r + r * (i as f32 / 6.0));
            }
        } else {
            ys.push(rect.top());
            ys.push(rect.top() + h * 0.52);
            ys.push(rect.bottom());
        }
        ys.sort_by(|a, b| a.total_cmp(b));
        ys.dedup_by(|a, b| (*a - *b).abs() < 0.15);

        let mut mesh = egui::epaint::Mesh::default();
        let mut row_count = 0_u32;
        for y in ys {
            let d_top = y - rect.top();
            let d_bot = rect.bottom() - y;
            let dx = if r > 0.5 && d_top < r {
                let dy = r - d_top;
                r - (r * r - dy * dy).max(0.0).sqrt()
            } else if r > 0.5 && d_bot < r {
                let dy = r - d_bot;
                r - (r * r - dy * dy).max(0.0).sqrt()
            } else {
                0.0
            };
            let lx = rect.left() + dx;
            let rx = rect.right() - dx;
            if rx <= lx + 0.2 {
                continue;
            }
            let t = ((y - rect.top()) / h).clamp(0.0, 1.0);
            let col = if t <= 0.52 {
                lerp_color32(FROST_SHEEN_TOP, mid_col, t / 0.52)
            } else {
                lerp_color32(mid_col, FROST_SHEEN_BOTTOM, (t - 0.52) / 0.48)
            };
            mesh.colored_vertex(egui::Pos2::new(lx, y), col);
            mesh.colored_vertex(egui::Pos2::new(rx, y), col);
            if row_count > 0 {
                let base = (row_count - 1) * 2;
                mesh.add_triangle(base, base + 1, base + 2);
                mesh.add_triangle(base + 1, base + 3, base + 2);
            }
            row_count += 1;
        }
        if row_count >= 2 {
            shapes.push(egui::Shape::mesh(mesh));
        }
    }

    // 4. 1.0px outer glass border
    let border_col = if gold_focus {
        Color32::from_rgba_unmultiplied(232, 176, 75, 145)
    } else if hovered {
        Color32::from_rgba_unmultiplied(255, 255, 255, 74)
    } else {
        FROST_GLASS_STROKE
    };
    shapes.push(egui::Shape::rect_stroke(
        rect,
        rounding,
        Stroke::new(1.0, border_col),
        egui::StrokeKind::Inside,
    ));

    shapes
}

pub fn paint_liquid_glass_panel(
    painter: &egui::Painter,
    rect: egui::Rect,
    rounding: CornerRadius,
    hovered: bool,
    gold_focus: bool,
) {
    for shape in liquid_glass_shapes(rect, rounding, hovered, gold_focus) {
        painter.add(shape);
    }
}

pub fn paint_status_dot(painter: &egui::Painter, center: egui::Pos2, status: WatchStatus) {
    painter.circle_filled(center, 3.5, status.dot_color());
}

pub fn paint_dropdown_chevron(painter: &egui::Painter, center: egui::Pos2, color: Color32) {
    let pts = vec![
        center + egui::vec2(-3.5, -1.8),
        center + egui::vec2(3.5, -1.8),
        center + egui::vec2(0.0, 2.5),
    ];
    painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
}

pub fn ease_out_cubic(t: f32) -> f32 {
    let clamped = t.clamp(0.0, 1.0);
    1.0 - (1.0 - clamped).powi(3)
}

#[cfg(test)]
mod tests {
    use super::{apply_theme, ease_out_cubic, liquid_glass_shapes};

    #[test]
    fn liquid_glass_shapes_has_no_top_rim_line() {
        let shapes = liquid_glass_shapes(
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(420.0, 44.0)),
            egui::CornerRadius::same(22),
            false,
            false,
        );
        assert!(
            shapes
                .iter()
                .all(|shape| !matches!(shape, egui::Shape::LineSegment { .. })),
            "liquid_glass_shapes should not emit any LineSegment top rim"
        );
    }

    #[test]
    fn apply_theme_clears_default_window_stroke() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let style = ctx.style_of(egui::Theme::Dark);
        assert_eq!(style.visuals.window_stroke, egui::Stroke::NONE);
    }

    #[test]
    fn ease_out_cubic_bounds_and_monotonic_curve() {
        assert_eq!(ease_out_cubic(-0.5), 0.0);
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        assert_eq!(ease_out_cubic(1.5), 1.0);

        let mid = ease_out_cubic(0.5);
        assert!((mid - 0.875).abs() < 1e-6, "expected 0.875 at t=0.5, got {mid}");

        let mut prev = ease_out_cubic(0.0);
        for i in 1..=20 {
            let t = i as f32 / 20.0;
            let cur = ease_out_cubic(t);
            assert!(
                cur >= prev && cur <= 1.0,
                "ease_out_cubic must be monotonic in [0, 1]: t={t}, prev={prev}, cur={cur}"
            );
            prev = cur;
        }
    }
}
