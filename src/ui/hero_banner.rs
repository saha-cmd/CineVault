use crate::image_cache::CachedTexture;
use crate::ui::theme;
use egui::{
    vec2, Align2, Color32, CornerRadius, Pos2, Rect, Shape, Stroke, StrokeKind, TextureId, Vec2,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeroBannerMode {
    LandscapeFill,
    PanoramicFitWithAmbient,
    PortraitAmbientBlur,
}

pub fn classify_hero_banner_mode(
    width: f32,
    height: f32,
    is_poster_only: bool,
) -> HeroBannerMode {
    if is_poster_only || width <= 0.0 || height <= 0.0 || (width / height) < 1.35 {
        HeroBannerMode::PortraitAmbientBlur
    } else if (width / height) > 2.25 {
        HeroBannerMode::PanoramicFitWithAmbient
    } else {
        HeroBannerMode::LandscapeFill
    }
}

pub fn ambient_blur_uv_rect() -> Rect {
    Rect::from_min_max(Pos2::new(0.03, 0.03), Pos2::new(0.97, 0.97))
}

pub fn compute_landscape_cover_uv(
    tex_size: Vec2,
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

pub fn compute_panoramic_fit_rect(
    tex_size: Vec2,
    container_rect: Rect,
    max_h_frac: f32,
) -> Rect {
    if tex_size.x <= 0.0 || tex_size.y <= 0.0 || container_rect.width() <= 0.0 {
        return container_rect;
    }
    let aspect = (tex_size.x / tex_size.y.max(1.0)).max(0.1);
    let showcase_h = (container_rect.height() * max_h_frac.clamp(0.25, 1.0)).max(1.0);

    let (fit_w, fit_h) = if container_rect.width() / aspect <= showcase_h {
        let w = container_rect.width();
        (w, w / aspect)
    } else {
        let h = showcase_h;
        (h * aspect, h)
    };

    let left = container_rect.left() + (container_rect.width() - fit_w) * 0.5;
    let top = container_rect.top() + (showcase_h - fit_h).max(0.0) * 0.42;
    Rect::from_min_size(Pos2::new(left, top), vec2(fit_w, fit_h))
}

pub fn compute_poster_rect(
    container_h: f32,
    aspect: Option<f32>,
    max_h: f32,
    min_h: f32,
) -> (f32, f32) {
    let clamped_min = min_h.min(max_h);
    let h = (container_h - 64.0).clamp(clamped_min, max_h).round();
    let ratio = aspect
        .filter(|a| a.is_finite() && *a > 0.0)
        .map(|a| a.clamp(0.62, 0.72))
        .unwrap_or(2.0 / 3.0);
    let w = (h * ratio).round();
    (w, h)
}

fn eval_gradient_alpha(stops: &[(f32, u8)], frac: f32) -> u8 {
    let first_f = stops.first().map(|s| s.0).unwrap_or(0.0);
    let last_f = stops.last().map(|s| s.0).unwrap_or(1.0);
    let f = frac.clamp(first_f, last_f);
    for w in stops.windows(2) {
        let (f0, a0) = w[0];
        let (f1, a1) = w[1];
        if f <= f1 {
            let t = if (f1 - f0).abs() > 1e-6 {
                ((f - f0) / (f1 - f0)).clamp(0.0, 1.0)
            } else {
                0.0
            };
            return (a0 as f32 + (a1 as f32 - a0 as f32) * t).round() as u8;
        }
    }
    stops.last().map(|s| s.1).unwrap_or(0)
}

fn color_with_alpha(base: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), alpha)
}

pub fn build_left_cinema_fade_mesh(rect: Rect, radius: f32, base_rgb: Color32) -> Shape {
    const STOPS: [(f32, u8); 5] = [
        (0.00, 215),
        (0.22, 155),
        (0.40, 88),
        (0.56, 32),
        (0.72, 0),
    ];
    let w = rect.width().max(1.0);
    let h = rect.height().max(1.0);
    let r = radius.min(w * 0.5).min(h * 0.5);
    let max_x = rect.left() + w * STOPS.last().unwrap().0;

    let mut xs: Vec<f32> = STOPS.iter().map(|(f, _)| rect.left() + w * f).collect();
    for i in 0..=6 {
        let theta = std::f32::consts::FRAC_PI_2 * (i as f32 / 6.0);
        let lx = rect.left() + r * (1.0 - theta.cos());
        if lx <= max_x {
            xs.push(lx);
        }
        let rx = rect.right() - r * (1.0 - theta.sin());
        if rx <= max_x {
            xs.push(rx);
        }
    }
    xs.sort_by(|a, b| a.total_cmp(b));
    xs.dedup_by(|a, b| (*a - *b).abs() < 0.05);

    let mut mesh = egui::epaint::Mesh::default();
    for (idx, &x) in xs.iter().enumerate() {
        let frac = ((x - rect.left()) / w).clamp(0.0, 1.0);
        let col = color_with_alpha(base_rgb, eval_gradient_alpha(&STOPS, frac));
        let dy = if r > 0.5 && x < rect.left() + r {
            let dx = (rect.left() + r) - x;
            r - (r * r - dx * dx).max(0.0).sqrt()
        } else if r > 0.5 && x > rect.right() - r {
            let dx = x - (rect.right() - r);
            r - (r * r - dx * dx).max(0.0).sqrt()
        } else {
            0.0
        };
        mesh.colored_vertex(Pos2::new(x, rect.top() + dy), col);
        mesh.colored_vertex(Pos2::new(x, rect.bottom() - dy), col);
        if idx > 0 {
            let base = ((idx - 1) * 2) as u32;
            mesh.add_triangle(base, base + 1, base + 2);
            mesh.add_triangle(base + 1, base + 3, base + 2);
        }
    }
    Shape::mesh(mesh)
}

pub fn build_vertical_cinema_melt_mesh(
    rect: Rect,
    radius: f32,
    base_rgb: Color32,
    max_bottom_alpha: u8,
) -> Shape {
    let stops: [(f32, u8); 7] = [
        (0.00, 0),
        (0.44, 0),
        (0.56, ((32.0 / 255.0) * max_bottom_alpha as f32).round() as u8),
        (0.68, ((92.0 / 255.0) * max_bottom_alpha as f32).round() as u8),
        (0.80, ((168.0 / 255.0) * max_bottom_alpha as f32).round() as u8),
        (0.91, ((226.0 / 255.0) * max_bottom_alpha as f32).round() as u8),
        (1.00, max_bottom_alpha),
    ];

    let w = rect.width().max(1.0);
    let h = rect.height().max(1.0);
    let r = radius.min(w * 0.5).min(h * 0.5);

    let mut ys: Vec<f32> = stops.iter().map(|(f, _)| rect.top() + h * f).collect();
    if r > 0.5 {
        for i in 0..=6 {
            let theta = std::f32::consts::FRAC_PI_2 * (i as f32 / 6.0);
            ys.push(rect.bottom() - r * (1.0 - theta.cos()));
        }
    }
    ys.sort_by(|a, b| a.total_cmp(b));
    ys.dedup_by(|a, b| (*a - *b).abs() < 0.05);

    let mut mesh = egui::epaint::Mesh::default();
    for (idx, &y) in ys.iter().enumerate() {
        let frac = ((y - rect.top()) / h).clamp(0.0, 1.0);
        let col = color_with_alpha(base_rgb, eval_gradient_alpha(&stops, frac));
        let dx = if r > 0.5 && y > rect.bottom() - r {
            let dy = y - (rect.bottom() - r);
            r - (r * r - dy * dy).max(0.0).sqrt()
        } else {
            0.0
        };
        mesh.colored_vertex(Pos2::new(rect.left() + dx, y), col);
        mesh.colored_vertex(Pos2::new(rect.right() - dx, y), col);
        if idx > 0 {
            let base = ((idx - 1) * 2) as u32;
            mesh.add_triangle(base, base + 1, base + 2);
            mesh.add_triangle(base + 1, base + 3, base + 2);
        }
    }
    Shape::mesh(mesh)
}

pub fn build_top_edge_vignette_mesh(rect: Rect, radius: f32, base_rgb: Color32) -> Shape {
    const STOPS: [(f32, u8); 4] = [(0.00, 55), (0.05, 32), (0.10, 12), (0.15, 0)];
    let w = rect.width().max(1.0);
    let h = rect.height().max(1.0);
    let r = radius.min(w * 0.5).min(h * 0.5);
    let max_y = rect.top() + h * STOPS.last().unwrap().0;

    let mut ys: Vec<f32> = STOPS.iter().map(|(f, _)| rect.top() + h * f).collect();
    if r > 0.5 {
        for i in 0..=6 {
            let theta = std::f32::consts::FRAC_PI_2 * (i as f32 / 6.0);
            let cy = rect.top() + r * (1.0 - theta.cos());
            if cy <= max_y {
                ys.push(cy);
            }
        }
    }
    ys.sort_by(|a, b| a.total_cmp(b));
    ys.dedup_by(|a, b| (*a - *b).abs() < 0.05);

    let mut mesh = egui::epaint::Mesh::default();
    for (idx, &y) in ys.iter().enumerate() {
        let frac = ((y - rect.top()) / h).clamp(0.0, 1.0);
        let col = color_with_alpha(base_rgb, eval_gradient_alpha(&STOPS, frac));
        let dx = if r > 0.5 && y < rect.top() + r {
            let dy = (rect.top() + r) - y;
            r - (r * r - dy * dy).max(0.0).sqrt()
        } else {
            0.0
        };
        mesh.colored_vertex(Pos2::new(rect.left() + dx, y), col);
        mesh.colored_vertex(Pos2::new(rect.right() - dx, y), col);
        if idx > 0 {
            let base = ((idx - 1) * 2) as u32;
            mesh.add_triangle(base, base + 1, base + 2);
            mesh.add_triangle(base + 1, base + 3, base + 2);
        }
    }
    Shape::mesh(mesh)
}

pub fn build_feathered_panoramic_mesh(pano_rect: Rect, tid: TextureId) -> Shape {
    const ALPHA_STOPS: [(f32, u8); 6] = [
        (0.00, 0),
        (0.10, 145),
        (0.20, 255),
        (0.80, 255),
        (0.90, 145),
        (1.00, 0),
    ];

    let mut mesh = egui::epaint::Mesh::with_texture(tid);
    for (idx, &(v, alpha)) in ALPHA_STOPS.iter().enumerate() {
        let y = pano_rect.top() + pano_rect.height() * v;
        let col = Color32::from_rgba_unmultiplied(255, 255, 255, alpha);
        mesh.vertices.push(egui::epaint::Vertex {
            pos: Pos2::new(pano_rect.left(), y),
            uv: Pos2::new(0.0, v),
            color: col,
        });
        mesh.vertices.push(egui::epaint::Vertex {
            pos: Pos2::new(pano_rect.right(), y),
            uv: Pos2::new(1.0, v),
            color: col,
        });
        if idx > 0 {
            let base = ((idx - 1) * 2) as u32;
            mesh.add_triangle(base, base + 1, base + 2);
            mesh.add_triangle(base + 1, base + 3, base + 2);
        }
    }
    Shape::mesh(mesh)
}

pub fn paint_rounded_poster_card(
    ui: &mut egui::Ui,
    poster_rect: Rect,
    rounding: CornerRadius,
    tex: Option<CachedTexture>,
) {
    if let Some(cached) = tex {
        let shadow = egui::epaint::Shadow {
            offset: [0, 8],
            blur: 22,
            spread: 0,
            color: Color32::from_rgba_unmultiplied(0, 0, 0, 145),
        };
        ui.painter().add(Shape::Rect(shadow.as_shape(poster_rect, rounding)));
        egui::Image::new((cached.id, poster_rect.size()))
            .corner_radius(rounding)
            .paint_at(ui, poster_rect);
        ui.painter().rect_stroke(
            poster_rect,
            rounding,
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 34)),
            StrokeKind::Inside,
        );
    } else {
        ui.painter().rect_filled(
            poster_rect,
            rounding,
            Color32::from_rgb(0x16, 0x1D, 0x29),
        );
        ui.painter().text(
            poster_rect.center(),
            Align2::CENTER_CENTER,
            "No Poster",
            egui::FontId::proportional(13.0),
            theme::TEXT_MUTED,
        );
        ui.painter().rect_stroke(
            poster_rect,
            rounding,
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 28)),
            StrokeKind::Inside,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_hero_banner_mode_handles_portrait_landscape_and_panoramic() {
        assert_eq!(
            classify_hero_banner_mode(500.0, 750.0, false),
            HeroBannerMode::PortraitAmbientBlur
        );
        assert_eq!(
            classify_hero_banner_mode(1920.0, 1080.0, true),
            HeroBannerMode::PortraitAmbientBlur
        );
        assert_eq!(
            classify_hero_banner_mode(0.0, 0.0, false),
            HeroBannerMode::PortraitAmbientBlur
        );

        assert_eq!(
            classify_hero_banner_mode(1280.0, 720.0, false),
            HeroBannerMode::LandscapeFill
        );
        assert_eq!(
            classify_hero_banner_mode(1280.0, 520.0, false),
            HeroBannerMode::PanoramicFitWithAmbient
        ); // 1280/520 = 2.46 > 2.25
        assert_eq!(
            classify_hero_banner_mode(1920.0, 400.0, false),
            HeroBannerMode::PanoramicFitWithAmbient
        ); // AniList 4.8
        assert_eq!(
            classify_hero_banner_mode(1600.0, 900.0, false),
            HeroBannerMode::LandscapeFill
        );
    }

    #[test]
    fn layout_math_preserves_panoramic_width_landscape_cover_and_poster_aspect_across_viewports() {
        // 1. Panoramic 1920x400 fits full width inside desktop containers without side cropping
        for (vw, vh) in [(1024.0_f32, 680.0_f32), (1360.0_f32, 860.0_f32), (1920.0_f32, 1080.0_f32)] {
            let hero_h = (vh * 0.44).clamp(340.0, 460.0);
            let container_w = (vw - 56.0).min(1440.0 - 56.0);
            let container = Rect::from_min_size(Pos2::ZERO, vec2(container_w, hero_h));
            let pano_rect = compute_panoramic_fit_rect(vec2(1920.0, 400.0), container, 0.86);
            assert!(
                (pano_rect.width() - container.width()).abs() < 1.0,
                "panoramic width {} != container {} at {vw}x{vh}",
                pano_rect.width(),
                container.width()
            );
            assert!(
                (pano_rect.width() / pano_rect.height() - 4.8).abs() < 0.05,
                "panoramic aspect distorted at {vw}x{vh}: {:?}",
                pano_rect
            );
            assert!(pano_rect.top() >= container.top());
            assert!(pano_rect.bottom() <= container.bottom());

            // 2. Landscape 16:9 cover UV avoids extreme vertical cropping
            let uv = compute_landscape_cover_uv(vec2(1280.0, 720.0), container, 0.58, 0.26);
            assert!(uv.width() >= 0.45 && uv.height() >= 0.45);
            assert!(uv.left() >= 0.0 && uv.right() <= 1.0);
            assert!(uv.top() >= 0.0 && uv.bottom() <= 1.0);

            // 3. Exact 2:3 poster bounds
            let (pw, ph) = compute_poster_rect(hero_h, None, 340.0, 240.0);
            assert!(ph >= 240.0 && ph <= 340.0);
            assert!((pw / ph - (2.0 / 3.0)).abs() < 0.02);
        }
    }
}
