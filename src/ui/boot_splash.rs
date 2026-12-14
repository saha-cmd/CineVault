use egui::epaint::PathShape;
use egui::{vec2, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Shape, Stroke};
use std::f32::consts::TAU;
use std::sync::OnceLock;
use std::time::Duration;

static LOGO_COLOR_IMAGE: OnceLock<Option<egui::ColorImage>> = OnceLock::new();

pub(crate) fn cinevault_logo_color_image() -> Option<&'static egui::ColorImage> {
    LOGO_COLOR_IMAGE
        .get_or_init(|| {
            let bytes = include_bytes!("../../assets/cinevault_logo.png");
            let img = image::load_from_memory(bytes).ok()?.into_rgba8();
            let size = [img.width() as usize, img.height() as usize];
            Some(egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw()))
        })
        .as_ref()
}

pub(crate) fn cinevault_logo_texture(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let id = egui::Id::unique("cinevault_brand_logo_tex");
    if let Some(existing) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return Some(existing);
    }
    let color_img = cinevault_logo_color_image()?;
    let tex = ctx.load_texture(
        "cinevault_brand_logo",
        color_img.clone(),
        egui::TextureOptions::LINEAR,
    );
    ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
    Some(tex)
}

pub(crate) fn paint_fallback_logo_emblem(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    alpha: f32,
) {
    let gold = rgba(0xE8, 0xB0, 0x4B, alpha);
    let gold_hi = rgba(0xFD, 0xE6, 0x8A, alpha * 0.95);
    painter.circle_filled(center, radius, rgba(0x08, 0x0A, 0x0F, alpha));
    painter.circle_stroke(center, radius * 0.94, Stroke::new((radius * 0.12).max(1.2), gold));
    painter.circle_stroke(center, radius * 0.42, Stroke::new((radius * 0.08).max(1.0), gold));
    let tri = vec![
        center + vec2(-radius * 0.14, -radius * 0.22),
        center + vec2(radius * 0.24, 0.0),
        center + vec2(-radius * 0.14, radius * 0.22),
    ];
    painter.add(Shape::Path(PathShape::convex_polygon(
        tri,
        gold,
        Stroke::new(0.8, gold_hi),
    )));
}

#[derive(Debug, Clone, Copy)]
pub struct BootConfig {
    pub total_duration: Duration,
    pub accent_rgb: (u8, u8, u8), // Noir Gold: #E8B04B
    pub enable_handoff: bool,
}

impl Default for BootConfig {
    fn default() -> Self {
        Self {
            total_duration: Duration::from_millis(2800),
            accent_rgb: (0xE8, 0xB0, 0x4B),
            enable_handoff: true,
        }
    }
}

#[derive(Debug, Clone, Copy)]
#[allow(dead_code)]
pub struct BootFrame {
    pub progress: f32,
    pub phase: u8,
    pub status_text: &'static str,
    pub load_pct: u8,

    // Phase 1: Projector Spark
    pub flare_opacity: f32,
    pub flare_scale_x: f32,
    pub glow_opacity: f32,
    pub glow_scale: f32,

    // Phase 2: Vault Dial & 6-Blade Aperture
    pub outer_arc_dash_offset: f32, // 392.0 -> 0.0
    pub outer_arc_rot_deg: f32,
    pub dial_ticks_opacity: f32,
    pub dial_ticks_rot_deg: f32,
    pub inner_track_rot_deg: f32,
    pub aperture_opacity: f32,
    pub iris_open_offset: f32,
    pub iris_spin_deg: f32,

    // Phase 3: Unlock Pulse & Core
    pub core_opacity: f32,
    pub core_scale: f32,
    pub shockwave_opacity: f32,
    pub shockwave_scale: f32,

    // Phase 4: Wordmark Lockup
    pub lockup_offset_y: f32,
    pub lockup_scale: f32,
    pub wordmark_opacity: f32,
    pub wordmark_letter_spacing_em: f32, // 0.42 -> 0.18
    pub wordmark_offset_y: f32,
    pub tagline_opacity: f32,

    // Phase 5: Workspace Handoff
    pub splash_opacity: f32,
    pub workspace_opacity: f32,
    pub workspace_scale: f32,
}

#[inline]
fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

#[inline]
fn seg(p: f32, a: f32, b: f32) -> f32 {
    clamp01((p - a) / (b - a))
}

#[inline]
fn ease_out_cubic(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

#[inline]
fn ease_in_out_cubic(t: f32) -> f32 {
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

#[inline]
fn ease_out_back(t: f32) -> f32 {
    const C1: f32 = 1.70158;
    const C3: f32 = C1 + 1.0;
    1.0 + C3 * (t - 1.0).powi(3) + C1 * (t - 1.0).powi(2)
}

pub fn eval_boot_frame(elapsed: Duration, cfg: &BootConfig) -> BootFrame {
    let p = clamp01(elapsed.as_secs_f32() / cfg.total_duration.as_secs_f32());

    let p_spark = seg(p, 0.0, 0.18);
    let p_spark_fade = seg(p, 0.18, 0.45);
    let p_arc = ease_in_out_cubic(seg(p, 0.12, 0.46));
    let p_ticks = ease_out_cubic(seg(p, 0.18, 0.44));
    let p_aperture_in = ease_out_cubic(seg(p, 0.20, 0.46));
    let p_unlock = ease_out_cubic(seg(p, 0.46, 0.66));
    let p_core = ease_out_back(seg(p, 0.48, 0.68));
    let p_shock = ease_out_cubic(seg(p, 0.47, 0.72));
    let p_shift = ease_in_out_cubic(seg(p, 0.60, 0.76));
    let p_title = ease_out_cubic(seg(p, 0.64, 0.84));
    let p_tag = ease_out_cubic(seg(p, 0.74, 0.90));
    let p_handoff = if cfg.enable_handoff {
        ease_in_out_cubic(seg(p, 0.88, 1.0))
    } else {
        0.0
    };

    let flare_opacity = if p < 0.18 {
        ease_out_cubic(p_spark) * 0.92
    } else {
        (1.0 - ease_out_cubic(p_spark_fade)).max(0.0) * 0.92
    };

    let (phase, status_text) = match p {
        x if x < 0.22 => (1, "Initializing GPU cinema pipeline…"),
        x if x < 0.48 => (2, "Mounting local media vault…"),
        x if x < 0.72 => (3, "Verifying 4K HDR & Atmos codecs…"),
        x if x < 0.88 => (4, "Vault unlocked · Loading library…"),
        _ => (5, "Ready"),
    };

    BootFrame {
        progress: p,
        phase,
        status_text,
        load_pct: (ease_out_cubic((p / 0.88).min(1.0)) * 100.0).round() as u8,

        flare_opacity,
        flare_scale_x: 0.05 + ease_out_cubic(p_spark) * 1.15,
        glow_opacity: (ease_out_cubic(p_spark) * 0.7 + p_unlock * 0.45).min(1.0) * (1.0 - p_handoff),
        glow_scale: 0.35 + ease_out_cubic(p_spark) * 0.55 + p_unlock * 0.35,

        outer_arc_dash_offset: 392.0 * (1.0 - p_arc),
        outer_arc_rot_deg: -45.0 + p_arc * 73.0 + p_unlock * 12.0,
        dial_ticks_opacity: p_ticks * 0.9,
        dial_ticks_rot_deg: -20.0 + p_ticks * 20.0 + p_unlock * 15.0,
        inner_track_rot_deg: 30.0 - p_ticks * 30.0 - p_unlock * 25.0,
        aperture_opacity: p_aperture_in * (1.0 - p_unlock * 0.25),
        iris_open_offset: 22.0 * (1.0 - p_aperture_in) + 26.0 * p_unlock,
        iris_spin_deg: -35.0 * (1.0 - p_aperture_in) + 38.0 * p_unlock,

        core_opacity: seg(p, 0.46, 0.58),
        core_scale: 0.25 + p_core * 0.75,
        shockwave_opacity: if p > 0.47 && p < 0.74 {
            (1.0 - p_shock) * 0.75
        } else {
            0.0
        },
        shockwave_scale: 0.65 + p_shock * 1.95,

        lockup_offset_y: -12.0 * p_shift,
        lockup_scale: 1.0 + p_handoff * 0.08,
        wordmark_opacity: p_title,
        wordmark_letter_spacing_em: 0.42 - p_title * 0.24,
        wordmark_offset_y: (1.0 - p_title) * 14.0,
        tagline_opacity: p_tag,

        splash_opacity: 1.0 - p_handoff,
        workspace_opacity: p_handoff,
        workspace_scale: 0.97 + p_handoff * 0.03,
    }
}

#[inline]
fn rgba(r: u8, g: u8, b: u8, opacity: f32) -> Color32 {
    let a = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

#[inline]
fn rotate_vec(v: egui::Vec2, angle_rad: f32) -> egui::Vec2 {
    let (s, c) = angle_rad.sin_cos();
    vec2(v.x * c - v.y * s, v.x * s + v.y * c)
}

pub fn render_boot_splash(ctx: &egui::Context, frame: &BootFrame, cfg: &BootConfig) {
    if frame.splash_opacity <= 0.001 {
        return;
    }

    let screen_rect = ctx.viewport_rect();
    let (gr, gg, gb) = cfg.accent_rgb;
    let splash_a = frame.splash_opacity.clamp(0.0, 1.0);

    egui::Area::new(egui::Id::unique("cinevault_boot_splash"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen_rect.min)
        .show(ctx, |ui| {
            let (rect, _resp) = ui.allocate_exact_size(screen_rect.size(), Sense::click_and_drag());
            let painter = ui.painter_at(rect);

            // Backdrop: Deep noir cinema background (#080A0F)
            painter.rect_filled(rect, CornerRadius::ZERO, rgba(0x08, 0x0A, 0x0F, splash_a));

            let scale = frame.lockup_scale;
            let center = rect.center() + vec2(0.0, frame.lockup_offset_y - 24.0);

            // Phase 1 — Projector Spark: concentric ambient glow
            if frame.glow_opacity > 0.001 {
                let glow_layers = [
                    (128.0, 0.025),
                    (92.0, 0.055),
                    (64.0, 0.10),
                    (40.0, 0.16),
                    (20.0, 0.24),
                ];
                for (base_r, weight) in glow_layers {
                    let r = base_r * frame.glow_scale * scale;
                    painter.circle_filled(
                        center,
                        r,
                        rgba(gr, gg, gb, frame.glow_opacity * weight),
                    );
                }
            }

            // Phase 1 — Horizontal anamorphic projector flare line
            if frame.flare_opacity > 0.001 {
                let flare_a = frame.flare_opacity * splash_a;
                let half_w = 185.0 * frame.flare_scale_x * scale;

                // Soft gold outer bloom
                let bloom_pts = vec![
                    center + vec2(-half_w, 0.0),
                    center + vec2(0.0, -5.0 * scale),
                    center + vec2(half_w, 0.0),
                    center + vec2(0.0, 5.0 * scale),
                ];
                painter.add(Shape::Path(PathShape::convex_polygon(
                    bloom_pts,
                    rgba(gr, gg, gb, flare_a * 0.28),
                    Stroke::NONE,
                )));

                // Tapered bright gold-white core
                let core_pts = vec![
                    center + vec2(-half_w * 0.78, 0.0),
                    center + vec2(0.0, -1.6 * scale),
                    center + vec2(half_w * 0.78, 0.0),
                    center + vec2(0.0, 1.6 * scale),
                ];
                painter.add(Shape::Path(PathShape::convex_polygon(
                    core_pts,
                    rgba(255, 245, 220, flare_a * 0.92),
                    Stroke::NONE,
                )));

                painter.circle_filled(
                    center,
                    3.2 * scale,
                    rgba(255, 250, 235, flare_a * 0.95),
                );
            }

            // Phase 2 — Vault Dial: Outer Arc
            let sweep = (1.0 - (frame.outer_arc_dash_offset / 392.0)).clamp(0.0, 1.0);
            if sweep > 0.001 {
                let arc_r = 62.0 * scale;
                let rot = frame.outer_arc_rot_deg.to_radians();
                let segs = ((sweep * 72.0).ceil() as usize).max(2);
                let mut pts = Vec::with_capacity(segs + 1);
                for i in 0..=segs {
                    let t = i as f32 / segs as f32;
                    let ang = rot + t * sweep * TAU;
                    pts.push(center + vec2(ang.cos() * arc_r, ang.sin() * arc_r));
                }
                painter.add(Shape::line(pts, Stroke::new(2.5, rgba(gr, gg, gb, splash_a))));
            }

            // Phase 2 — Dial Ticks (24 radial ticks, every 4th longer/brighter)
            if frame.dial_ticks_opacity > 0.001 {
                let ticks_a = frame.dial_ticks_opacity * splash_a;
                let rot = frame.dial_ticks_rot_deg.to_radians();
                for i in 0..24 {
                    let ang = rot + (i as f32 / 24.0) * TAU;
                    let dir = vec2(ang.cos(), ang.sin());
                    let is_major = i % 4 == 0;
                    let r_in = if is_major { 48.0 } else { 51.0 } * scale;
                    let r_out = if is_major { 55.5 } else { 54.5 } * scale;
                    let width = if is_major { 1.6 } else { 1.0 };
                    let alpha = if is_major { ticks_a } else { ticks_a * 0.45 };
                    painter.line_segment(
                        [center + dir * r_in, center + dir * r_out],
                        Stroke::new(width, rgba(gr, gg, gb, alpha)),
                    );
                }

                // Phase 2 — Subtle segmented inner track counter-rotating
                let inner_r = 44.0 * scale;
                let inner_rot = frame.inner_track_rot_deg.to_radians();
                let inner_a = ticks_a * 0.42;
                for i in 0..12 {
                    let a0 = inner_rot + (i as f32 / 12.0) * TAU;
                    let a1 = a0 + (TAU / 12.0) * 0.55;
                    let mut pts = Vec::with_capacity(5);
                    for s in 0..=4 {
                        let ang = a0 + (a1 - a0) * (s as f32 / 4.0);
                        pts.push(center + vec2(ang.cos() * inner_r, ang.sin() * inner_r));
                    }
                    painter.add(Shape::line(pts, Stroke::new(1.0, rgba(gr, gg, gb, inner_a))));
                }
            }

            // Phase 2 — 6-Blade Iris Aperture
            if frame.aperture_opacity > 0.001 {
                let ap_a = frame.aperture_opacity * splash_a;
                let spin_rad = frame.iris_spin_deg.to_radians();
                let open_off = frame.iris_open_offset * scale;
                let blade_fill = rgba(0x13, 0x18, 0x22, ap_a * 0.94);
                let blade_stroke = Stroke::new(1.0, rgba(gr, gg, gb, ap_a * 0.85));

                // Local blade polygon in blade space (pointing radially along +X)
                let local_blade = [
                    vec2(-2.0 * scale, -10.0 * scale),
                    vec2(16.0 * scale, -13.0 * scale),
                    vec2(22.0 * scale, 2.0 * scale),
                    vec2(4.0 * scale, 11.0 * scale),
                ];

                for k in 0..6 {
                    let ang = spin_rad + (k as f32) * (TAU / 6.0);
                    let radial_dir = vec2(ang.cos(), ang.sin());
                    let blade_origin = center + radial_dir * open_off;
                    let pts: Vec<Pos2> = local_blade
                        .iter()
                        .map(|&v| blade_origin + rotate_vec(v, ang))
                        .collect();
                    painter.add(Shape::Path(PathShape::convex_polygon(
                        pts,
                        blade_fill,
                        blade_stroke,
                    )));
                }
            }

            // Phase 3 — Shockwave Ring
            if frame.shockwave_opacity > 0.001 {
                let shock_r = 46.0 * frame.shockwave_scale * scale;
                painter.circle_stroke(
                    center,
                    shock_r,
                    Stroke::new(1.8, rgba(gr, gg, gb, frame.shockwave_opacity * splash_a)),
                );
            }

            // Phase 3 — Glowing Core (circular Noir Gold film-reel & play-triangle emblem)
            if frame.core_opacity > 0.001 {
                let core_a = frame.core_opacity * splash_a;
                let core_s = frame.core_scale * scale;

                painter.circle_filled(center, 46.0 * core_s, rgba(gr, gg, gb, core_a * 0.14));
                let emblem_size = 86.0 * core_s;
                let emblem_rect = Rect::from_center_size(center, vec2(emblem_size, emblem_size));
                if let Some(tex) = cinevault_logo_texture(ctx) {
                    let tint_a = (core_a * 255.0).round().clamp(0.0, 255.0) as u8;
                    painter.image(
                        tex.id(),
                        emblem_rect,
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::from_white_alpha(tint_a),
                    );
                } else {
                    paint_fallback_logo_emblem(&painter, center, emblem_size * 0.5, core_a);
                }
            }

            // Phase 4 — Wordmark Lockup ("CINEVAULT") with animated letter spacing
            if frame.wordmark_opacity > 0.001 {
                let wm_a = frame.wordmark_opacity * splash_a;
                let font_size = 24.0;
                let font_id = FontId::proportional(font_size);
                let wm_color = rgba(0xF8, 0xF3, 0xE6, wm_a);
                let spacing = frame.wordmark_letter_spacing_em * font_size;
                let word = "CINEVAULT";

                let mut widths = Vec::with_capacity(word.len());
                let mut total_w = 0.0_f32;
                for ch in word.chars() {
                    let mut buf = [0u8; 4];
                    let s = ch.encode_utf8(&mut buf);
                    let galley = painter.layout_no_wrap(s.to_owned(), font_id.clone(), wm_color);
                    let w = galley.rect.width();
                    total_w += w;
                    widths.push((ch, w));
                }
                if widths.len() > 1 {
                    total_w += spacing * (widths.len() - 1) as f32;
                }

                let wm_y = center.y + 88.0 + frame.wordmark_offset_y;
                let mut cursor_x = center.x - total_w * 0.5;
                for (ch, w) in widths {
                    let mut buf = [0u8; 4];
                    let s = ch.encode_utf8(&mut buf);
                    painter.text(
                        Pos2::new(cursor_x + w * 0.5, wm_y),
                        Align2::CENTER_CENTER,
                        s,
                        font_id.clone(),
                        wm_color,
                    );
                    cursor_x += w + spacing;
                }
            }

            // Phase 4 — Tagline
            if frame.tagline_opacity > 0.001 {
                let tag_a = frame.tagline_opacity * splash_a;
                let tag_y = center.y + 88.0 + frame.wordmark_offset_y + 22.0;
                painter.text(
                    Pos2::new(center.x, tag_y),
                    Align2::CENTER_CENTER,
                    "PERSONAL CINEMA ARCHIVE",
                    FontId::proportional(11.5),
                    rgba(0xB8, 0xA6, 0x82, tag_a * 0.85),
                );
            }

            // Phase 4/5 — Bottom Progress Strip
            let bar_w = 220.0_f32.min((rect.width() - 48.0).max(120.0));
            let bar_h = 2.0;
            let bar_y = (rect.bottom() - 52.0).max(center.y + 135.0);
            let bar_rect = Rect::from_center_size(Pos2::new(rect.center().x, bar_y), vec2(bar_w, bar_h));

            painter.rect_filled(
                bar_rect,
                CornerRadius::same(1),
                rgba(0x1E, 0x24, 0x30, splash_a * 0.9),
            );
            let fill_frac = (frame.load_pct as f32 / 100.0).clamp(0.0, 1.0);
            if fill_frac > 0.0 {
                let fill_rect = Rect::from_min_size(
                    bar_rect.min,
                    vec2(bar_rect.width() * fill_frac, bar_h),
                );
                painter.rect_filled(
                    fill_rect,
                    CornerRadius::same(1),
                    rgba(gr, gg, gb, splash_a),
                );
            }

            let label_y = bar_rect.top() - 8.0;
            let label_font = FontId::proportional(11.0);
            painter.text(
                Pos2::new(bar_rect.left(), label_y),
                Align2::LEFT_BOTTOM,
                frame.status_text,
                label_font.clone(),
                rgba(0x9C, 0xA3, 0xAF, splash_a * 0.9),
            );
            painter.text(
                Pos2::new(bar_rect.right(), label_y),
                Align2::RIGHT_BOTTOM,
                format!("{}%", frame.load_pct),
                label_font,
                rgba(gr, gg, gb, splash_a * 0.95),
            );
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Pos2, RawInput, Rect};

    #[test]
    fn eval_boot_frame_transitions_all_5_phases_and_bounds() {
        let cfg = BootConfig::default();

        let f1 = eval_boot_frame(Duration::from_millis(100), &cfg);
        assert_eq!(f1.phase, 1);
        assert_eq!(f1.splash_opacity, 1.0);
        assert_eq!(f1.workspace_opacity, 0.0);
        assert!(f1.load_pct < 30);

        let f2 = eval_boot_frame(Duration::from_millis(900), &cfg);
        assert_eq!(f2.phase, 2);
        assert_eq!(f2.splash_opacity, 1.0);
        assert_eq!(f2.workspace_opacity, 0.0);
        assert!(f2.outer_arc_dash_offset < 392.0);

        let f3 = eval_boot_frame(Duration::from_millis(1650), &cfg);
        assert_eq!(f3.phase, 3);
        assert!(f3.core_opacity > 0.5);
        assert!(f3.shockwave_opacity > 0.0);

        let f4 = eval_boot_frame(Duration::from_millis(2200), &cfg);
        assert_eq!(f4.phase, 4);
        assert!(f4.wordmark_opacity > 0.5);
        assert!(f4.wordmark_letter_spacing_em < 0.42);
        assert!(f4.load_pct >= 90);

        let f5_mid = eval_boot_frame(Duration::from_millis(2630), &cfg);
        assert_eq!(f5_mid.phase, 5);
        assert_eq!(f5_mid.load_pct, 100);
        assert!(f5_mid.splash_opacity > 0.0 && f5_mid.splash_opacity < 1.0);
        assert!(f5_mid.workspace_opacity > 0.0 && f5_mid.workspace_opacity < 1.0);

        let f5_end = eval_boot_frame(Duration::from_millis(2800), &cfg);
        assert_eq!(f5_end.phase, 5);
        assert_eq!(f5_end.progress, 1.0);
        assert_eq!(f5_end.load_pct, 100);
        assert_eq!(f5_end.splash_opacity, 0.0);
        assert_eq!(f5_end.workspace_opacity, 1.0);
    }

    #[test]
    fn render_boot_splash_runs_cleanly_in_headless_egui() {
        let ctx = egui::Context::default();
        let cfg = BootConfig::default();

        for ms in [0, 300, 900, 1650, 2200, 2650, 2800] {
            let frame = eval_boot_frame(Duration::from_millis(ms), &cfg);
            let raw_input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0))),
                ..Default::default()
            };
            let mut output = ctx.run_ui(raw_input, |ui| {
                render_boot_splash(ui.ctx(), &frame, &cfg);
            });
            output.textures_delta.clear();
            if frame.splash_opacity > 0.001 {
                assert!(
                    !output.shapes.is_empty(),
                    "expected painted shapes at {ms} ms"
                );
            }
        }
    }
}
