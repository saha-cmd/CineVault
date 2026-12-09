use crate::models::{MediaCategory, WatchStatus};
use egui::{Color32, CornerRadius, Margin, Stroke, Visuals};

// Dark Obsidian / Glassmorphic Showcase Palette
pub const BG_WINDOW: Color32 = Color32::from_rgb(0x0B, 0x0E, 0x14);
pub const BG_ELEVATED: Color32 = Color32::from_rgb(0x16, 0x1B, 0x24);
pub const BG_PANEL: Color32 = BG_ELEVATED;
pub const BG_CARD: Color32 = Color32::from_rgb(0x16, 0x1B, 0x24);
pub const BG_CARD_HOVER: Color32 = Color32::from_rgb(0x1C, 0x22, 0x2F);
pub const BG_CW_CARD: Color32 = Color32::from_rgb(0x1A, 0x1F, 0x29);
pub const BG_CW_CARD_HOVER: Color32 = Color32::from_rgb(0x21, 0x28, 0x36);
pub const BG_INPUT: Color32 = Color32::from_rgb(0x0F, 0x14, 0x1D);

// Frosted / Hairline Surfaces & Borders (exact alpha values)
pub const FROST_GLASS_FILL: Color32 = Color32::from_rgba_premultiplied(34, 34, 34, 34);
pub const FROST_GLASS_STROKE: Color32 = Color32::from_rgba_premultiplied(52, 52, 52, 52);
pub const FROST_CTRL_STROKE: Color32 = Color32::from_rgba_premultiplied(50, 50, 50, 50);
pub const KEYCAP_FILL: Color32 = Color32::from_rgba_premultiplied(24, 24, 24, 24);
pub const HERO_SECONDARY_FILL: Color32 = Color32::from_rgba_premultiplied(22, 27, 37, 200);
pub const HERO_SECONDARY_STROKE: Color32 = Color32::from_rgba_premultiplied(45, 45, 45, 45);
pub const RATING_PILL_FILL: Color32 = Color32::from_rgba_premultiplied(13, 17, 24, 215);
pub const RATING_PILL_STROKE: Color32 = Color32::from_rgba_premultiplied(28, 28, 28, 28);

pub const BORDER_CARD: Color32 = Color32::from_rgb(0x23, 0x2A, 0x38);
pub const BORDER_CW_CARD: Color32 = Color32::from_rgb(0x2A, 0x32, 0x41);
pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(0x23, 0x2A, 0x38);
pub const BORDER_HOVER: Color32 = Color32::from_rgb(0x58, 0x65, 0xF2);

// Brand & Semantic Accents
pub const PRIMARY: Color32 = Color32::from_rgb(0x58, 0x65, 0xF2);
pub const PRIMARY_HOVER: Color32 = Color32::from_rgb(0x4F, 0x46, 0xE5);
pub const INDIGO_PROGRESS: Color32 = Color32::from_rgb(0x63, 0x66, 0xF1);
pub const GOLD_RATING: Color32 = Color32::from_rgb(0xFB, 0xBF, 0x24);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(0xF8, 0xFA, 0xFC);
pub const TEXT_NAV_INACTIVE: Color32 = Color32::from_rgb(0xE2, 0xE8, 0xF0);
pub const TEXT_HERO_EYEBROW: Color32 = Color32::from_rgb(0xCB, 0xD5, 0xE1);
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

pub fn apply_theme(ctx: &egui::Context) {
    let mut visuals = Visuals::dark();

    visuals.window_fill = BG_PANEL;
    visuals.panel_fill = BG_WINDOW;
    visuals.extreme_bg_color = BG_INPUT;
    visuals.faint_bg_color = BG_CARD;

    visuals.window_corner_radius = CornerRadius::same(12);
    visuals.window_stroke = Stroke::new(1.0, BORDER_SUBTLE);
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
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.widgets.active.corner_radius = CornerRadius::same(8);

    visuals.selection.bg_fill = PRIMARY.linear_multiply(0.35);
    visuals.selection.stroke = Stroke::new(1.0, PRIMARY);
    visuals.hyperlink_color = Color32::from_rgb(0x81, 0x8C, 0xF8);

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

pub fn status_accent(status: WatchStatus) -> Color32 {
    match status {
        WatchStatus::Watching => Color32::from_rgb(0x86, 0xEF, 0xAC),
        WatchStatus::Completed => Color32::from_rgb(0x5E, 0xEA, 0xD4),
        WatchStatus::PlanToWatch => Color32::from_rgb(0x93, 0xC5, 0xFD),
        WatchStatus::WatchLater => Color32::from_rgb(0xFC, 0xD3, 0x4D),
        WatchStatus::OnHold => Color32::from_rgb(0xFD, 0xBA, 0x74),
        WatchStatus::Dropped => Color32::from_rgb(0xFC, 0xA5, 0xA5),
    }
}

/// Returns `(fill_bg, border_stroke, text_color)` for bottom status pills on grid cards.
pub fn status_pill_colors(status: WatchStatus) -> (Color32, Color32, Color32) {
    match status {
        WatchStatus::Watching => (
            Color32::from_rgb(0x23, 0x4E, 0x42),
            Color32::from_rgb(0x2F, 0x67, 0x57),
            Color32::from_rgb(0x86, 0xEF, 0xAC),
        ),
        WatchStatus::PlanToWatch => (
            Color32::from_rgb(0x2A, 0x42, 0x60),
            Color32::from_rgb(0x37, 0x56, 0x7D),
            Color32::from_rgb(0x93, 0xC5, 0xFD),
        ),
        WatchStatus::Completed => (
            Color32::from_rgb(0x19, 0x3E, 0x37),
            Color32::from_rgb(0x27, 0x5B, 0x51),
            Color32::from_rgb(0x5E, 0xEA, 0xD4),
        ),
        WatchStatus::WatchLater => (
            Color32::from_rgb(0x3B, 0x2D, 0x16),
            Color32::from_rgb(0x5A, 0x44, 0x21),
            Color32::from_rgb(0xFC, 0xD3, 0x4D),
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
    let text_col = if selected { Color32::WHITE } else { TEXT_MUTED };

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

pub fn ease_out_cubic(t: f32) -> f32 {
    let clamped = t.clamp(0.0, 1.0);
    1.0 - (1.0 - clamped).powi(3)
}

#[cfg(test)]
mod tests {
    use super::ease_out_cubic;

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
