use crate::image_cache::ImageCache;
use crate::models::{format_timestamp, AppEvent, LibraryEntry, MediaItem, WatchStatus};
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
pub const TITLE_HEIGHT: f32 = 36.0;

pub fn grid_columns(available_width: f32) -> usize {
    let available = (available_width - 32.0).max(CARD_WIDTH);
    ((available + SPACING) / (CARD_WIDTH + SPACING))
        .floor()
        .max(1.0) as usize
}

pub enum PosterCardMode<'a> {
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
    IncrementEpisode,
    RemoveFromLibrary,
}

pub fn draw_poster_card(
    ui: &mut egui::Ui,
    id_salt: &str,
    mode: PosterCardMode<'_>,
    image_cache: &mut ImageCache,
    runtime: &tokio::runtime::Runtime,
    tx: &mpsc::Sender<AppEvent>,
) -> Option<PosterCardAction> {
    let mut action: Option<PosterCardAction> = None;

    let (title, poster_path, release_year, primary_rating, secondary_tmdb, category, is_episodic) =
        match &mode {
            PosterCardMode::Discover { item, .. } => (
                item.title.as_str(),
                item.poster_path.as_str(),
                item.release_year.as_str(),
                item.primary_rating(),
                (item.imdb_rating > 0.0 && item.tmdb_rating > 0.0).then_some(item.tmdb_rating),
                item.badge_category(),
                item.is_episodic(),
            ),
            PosterCardMode::Library { entry } => (
                entry.title.as_str(),
                entry.poster_path.as_str(),
                entry.release_year.as_str(),
                entry.primary_rating(),
                (entry.imdb_rating > 0.0 && entry.tmdb_rating > 0.0).then_some(entry.tmdb_rating),
                entry.badge_category(),
                entry.is_episodic(),
            ),
        };

    let card_id = ui.make_persistent_id(format!("poster_card_{id_salt}"));
    let was_hovered = ui.data(|d| d.get_temp::<bool>(card_id).unwrap_or(false));

    // Paint the border inside the frame rect after layout so card width stays exactly CARD_WIDTH.
    let frame = egui::Frame::new()
        .fill(if was_hovered {
            theme::BG_CARD_HOVER
        } else {
            theme::BG_CARD
        })
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(12))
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

                let tex_id =
                    image_cache.get_or_request(ui.ctx(), "w342", poster_path, runtime, tx);

                if let Some(tid) = tex_id {
                    let img = egui::Image::new((tid, vec2(POSTER_WIDTH, POSTER_HEIGHT)))
                        .corner_radius(CornerRadius::same(8));
                    img.paint_at(ui, poster_rect);
                } else {
                    ui.painter().rect_filled(
                        poster_rect,
                        CornerRadius::same(8),
                        Color32::from_rgb(0x1B, 0x22, 0x2F),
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
                        egui::FontId::proportional(13.0),
                        theme::TEXT_MUTED,
                    );
                }

                if let PosterCardMode::Library { entry } = &mode {
                    if entry.status == WatchStatus::Watching && entry.paused_at_seconds > 0 {
                        let bottom_offset = if entry.runtime > 0 { 3.0 } else { 0.0 };
                        if entry.runtime > 0 {
                            let total_secs = (entry.runtime * 60).max(1) as f32;
                            let frac = (entry.paused_at_seconds as f32 / total_secs).clamp(0.0, 1.0);
                            let bar_track = Rect::from_min_max(
                                Pos2::new(poster_rect.left(), poster_rect.bottom() - 3.0),
                                poster_rect.max,
                            );
                            ui.painter().rect_filled(
                                bar_track,
                                CornerRadius::ZERO,
                                Color32::from_rgba_unmultiplied(11, 15, 23, 190),
                            );
                            let fill_w = (bar_track.width() * frac).max(3.0);
                            let bar_fill = Rect::from_min_size(bar_track.min, vec2(fill_w, 3.0));
                            ui.painter().rect_filled(
                                bar_fill,
                                CornerRadius::ZERO,
                                Color32::from_rgb(0x3B, 0x82, 0xF6),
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
                            Color32::from_rgba_unmultiplied(11, 15, 23, 215),
                        );
                        ui.painter().rect_stroke(
                            badge_rect,
                            CornerRadius::same(6),
                            Stroke::new(1.0, Color32::from_rgba_unmultiplied(59, 130, 246, 140)),
                            StrokeKind::Inside,
                        );
                        ui.painter().galley(
                            Pos2::new(badge_rect.left() + 6.0, badge_rect.top() + 3.0),
                            galley,
                            Color32::from_rgb(0xE2, 0xE8, 0xF0),
                        );
                    }
                }

                if poster_resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                if poster_resp.clicked() {
                    action = Some(PosterCardAction::OpenDetails);
                }
            });

            // 2. Metadata Row (below poster): constrained to full INNER_WIDTH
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

                    if let Some((source, rating)) = primary_rating {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let badge_text = format!("★ {:.1} {}", rating, source);
                            let font_size = if source == "IMDb" { 11.5 } else { 10.5 };
                            let resp = ui.add(
                                egui::Label::new(
                                    RichText::new(badge_text)
                                        .size(font_size)
                                        .strong()
                                        .color(theme::GOLD_RATING),
                                )
                                .truncate()
                                .selectable(false),
                            );
                            if let Some(tmdb_val) = secondary_tmdb {
                                resp.on_hover_text(format!(
                                    "IMDb ★ {:.1} • TMDB ★ {:.1}",
                                    rating, tmdb_val
                                ));
                            }
                        });
                    }
                },
            );

            // 3. Title (below metadata): wrapped 2-line container of fixed height
            let (title_rect, title_box_resp) =
                ui.allocate_exact_size(vec2(INNER_WIDTH, TITLE_HEIGHT), Sense::click());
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
            if title_box_resp.clicked() || title_label_resp.clicked() {
                action = Some(PosterCardAction::OpenDetails);
            }

            // 4. Library Controls (only in My Library) + 5. Status Dropdown (bottom)
            match &mode {
                PosterCardMode::Discover { saved_status, .. } => {
                    let combo_label = match saved_status {
                        Some(st) => st.as_str().to_string(),
                        None => "+ Add to Library".to_string(),
                    };

                    egui::ComboBox::from_id_salt(format!("disc_status_{id_salt}"))
                        .width(INNER_WIDTH)
                        .truncate()
                        .selected_text(RichText::new(combo_label).size(12.0).color(
                            if let Some(st) = saved_status {
                                theme::status_accent(*st)
                            } else {
                                theme::TEXT_PRIMARY
                            },
                        ))
                        .show_ui(ui, |ui| {
                            for status in WatchStatus::ALL {
                                let is_selected = *saved_status == Some(status);
                                if ui
                                    .selectable_label(is_selected, status.as_str())
                                    .clicked()
                                {
                                    action = Some(PosterCardAction::SetStatus(status));
                                }
                            }
                        });
                }
                PosterCardMode::Library { entry } => {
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

                    egui::ComboBox::from_id_salt(format!("lib_status_{id_salt}"))
                        .width(INNER_WIDTH)
                        .truncate()
                        .selected_text(
                            RichText::new(entry.status.as_str())
                                .size(12.0)
                                .color(theme::status_accent(entry.status)),
                        )
                        .show_ui(ui, |ui| {
                            for status in WatchStatus::ALL {
                                if ui
                                    .selectable_label(entry.status == status, status.as_str())
                                    .clicked()
                                {
                                    action = Some(PosterCardAction::SetStatus(status));
                                }
                            }
                        });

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
                }
            }
        });
    });

    let hovered_now = frame_resp.response.hovered()
        || ui.rect_contains_pointer(frame_resp.response.rect);
    ui.data_mut(|d| d.insert_temp(card_id, hovered_now));

    let border_stroke = Stroke::new(
        if hovered_now { 1.5 } else { 1.0 },
        if hovered_now {
            theme::BORDER_HOVER
        } else {
            theme::BORDER_SUBTLE
        },
    );
    ui.painter().rect_stroke(
        Rect::from_min_size(
            frame_resp.response.rect.min,
            vec2(CARD_WIDTH, frame_resp.response.rect.height()),
        ),
        CornerRadius::same(12),
        border_stroke,
        StrokeKind::Inside,
    );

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
    fn discover_cards_vertical_portrait_and_non_overlapping() {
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
            "A Remarkably Long Web Series Title That Wraps Across More Than Two Lines Easily",
        );

        let mut short_rect = Rect::NOTHING;
        let mut long_rect = Rect::NOTHING;
        let mut shapes = Vec::new();

        for _ in 0..2 {
            shapes = run_headless_frame(&ctx, vec2(1024.0, 680.0), |ui| {
                ui.horizontal_top(|ui| {
                    let r1 = ui.scope(|ui| {
                        draw_poster_card(
                            ui,
                            "d1",
                            PosterCardMode::Discover {
                                item: &short_item,
                                saved_status: None,
                            },
                            &mut cache,
                            &rt,
                            &tx,
                        );
                    });
                    short_rect = r1.response.rect;

                    let r2 = ui.scope(|ui| {
                        draw_poster_card(
                            ui,
                            "d2",
                            PosterCardMode::Discover {
                                item: &long_item,
                                saved_status: Some(WatchStatus::Watching),
                            },
                            &mut cache,
                            &rt,
                            &tx,
                        );
                    });
                    long_rect = r2.response.rect;
                });
            });
        }

        // Exact width and portrait orientation
        assert!((short_rect.width() - CARD_WIDTH).abs() < 0.5, "short={short_rect:?}");
        assert!((long_rect.width() - CARD_WIDTH).abs() < 0.5, "long={long_rect:?}");
        assert!(short_rect.height() > short_rect.width());
        assert!(
            (short_rect.height() - long_rect.height()).abs() < 0.5,
            "short_h={} long_h={}",
            short_rect.height(),
            long_rect.height()
        );

        // Verify metadata row year & rating do not overlap and stack vertically below poster
        let texts = collect_text_rects(&shapes);
        let year_rect = texts
            .iter()
            .find(|(t, r)| t == "2026" && long_rect.contains(r.center()))
            .unwrap_or_else(|| panic!("missing 2026 in long card {long_rect:?}; texts={texts:?}"))
            .1;
        let rating_rect = texts
            .iter()
            .find(|(t, r)| t == "★ 8.4 IMDb" && long_rect.contains(r.center()))
            .unwrap_or_else(|| panic!("missing rating in long card {long_rect:?}; texts={texts:?}"))
            .1;
        let badge_rect = texts
            .iter()
            .find(|(t, r)| t == "Web Series" && long_rect.contains(r.center()))
            .expect("missing badge in long card")
            .1;
        let poster_label = texts
            .iter()
            .find(|(t, r)| t == "No Poster" && long_rect.contains(r.center()))
            .expect("missing poster placeholder in long card")
            .1;

        assert!(poster_label.bottom() < badge_rect.top());
        assert!(badge_rect.right() < year_rect.left());
        assert!(year_rect.right() + 4.0 < rating_rect.left());
        assert!(rating_rect.right() <= long_rect.right());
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
            let shapes = run_headless_frame(&ctx, vec2(win_w, win_h), |ui| {
                egui::CentralPanel::default()
                    .frame(
                        egui::Frame::new()
                            .fill(theme::BG_WINDOW)
                            .inner_margin(Margin::same(18)),
                    )
                    .show(ui, |ui| {
                        crate::ui::discover::render_discover_view(
                            ui,
                            crate::ui::discover::DiscoverViewState {
                                category: crate::models::MediaCategory::All,
                                selected_genre: crate::models::MediaGenre::All,
                                active_query: "",
                                items: &items,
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
                    rect.right() <= win_w - 18.0,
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
