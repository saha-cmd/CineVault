use crate::image_cache::ImageCache;
use crate::models::{AppEvent, LibraryEntry, LibrarySort, WatchPriority, WatchStatus};
use crate::ui::poster_card::{
    discover_grid_layout, layout_discover_poster_card_with_badge,
    paint_discover_poster_card_visual_with_badge, DeferredDiscoverCard, PosterCardAction,
    WatchingProgressBadge, DISCOVER_NARROW_BREAKPOINT, TRENDING_ROW_SPACING, TRENDING_SPACING,
};
use crate::ui::theme;
use egui::{Align, Color32, CornerRadius, Layout, Margin, RichText, ScrollArea, Stroke};
use std::collections::HashMap;
use std::sync::mpsc;

pub enum LibraryUiAction {
    SelectStatusFilter(Option<WatchStatus>),
    SearchChanged(String),
    SortChanged(LibrarySort),
    OpenDetails(LibraryEntry),
    #[allow(dead_code)]
    SetStatus {
        imdb_id: String,
        tmdb_id: i64,
        media_type: String,
        status: WatchStatus,
    },
    #[allow(dead_code)]
    SetWatchPriority {
        imdb_id: String,
        tmdb_id: i64,
        media_type: String,
        priority: WatchPriority,
    },
    #[allow(dead_code)]
    IncrementEpisode {
        imdb_id: String,
        tmdb_id: i64,
        media_type: String,
    },
    #[allow(dead_code)]
    RemoveEntry {
        imdb_id: String,
        tmdb_id: i64,
        media_type: String,
    },
    SwitchToDiscover,
    ClearFilters,
}

pub struct LibraryViewState<'a> {
    pub entries: &'a [LibraryEntry],
    pub status_filter: Option<WatchStatus>,
    pub total_count: usize,
    pub status_counts: &'a HashMap<WatchStatus, usize>,
    pub search_query: &'a str,
    pub sort: LibrarySort,
}

pub fn render_library_view(
    ui: &mut egui::Ui,
    state: LibraryViewState<'_>,
    image_cache: &mut ImageCache,
    runtime: &tokio::runtime::Runtime,
    tx: &mpsc::Sender<AppEvent>,
) -> Option<LibraryUiAction> {
    let mut action: Option<LibraryUiAction> = None;

    // Header + Sort / Search row
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("My Library ({})", state.total_count))
                .size(20.0)
                .strong()
                .color(theme::TEXT_PRIMARY),
        );

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let mut current_sort = state.sort;
            egui::ComboBox::from_id_salt("library_sort_combo")
                .width(155.0)
                .selected_text(state.sort.label())
                .show_ui(ui, |ui| {
                    for s in LibrarySort::ALL {
                        if ui
                            .selectable_value(&mut current_sort, s, s.label())
                            .clicked()
                        {
                            action = Some(LibraryUiAction::SortChanged(s));
                        }
                    }
                });

            ui.label(
                RichText::new("Sort:")
                    .size(12.5)
                    .color(theme::TEXT_MUTED),
            );

            ui.add_space(10.0);

            let mut local_q = state.search_query.to_string();
            if !local_q.is_empty() {
                if ui.small_button("×").on_hover_text("Clear filter").clicked() {
                    action = Some(LibraryUiAction::SearchChanged(String::new()));
                }
            }
            let search_edit = egui::TextEdit::singleline(&mut local_q)
                .desired_width(220.0)
                .hint_text("Filter library by title, genre, notes...");
            if ui.add(search_edit).changed() {
                action = Some(LibraryUiAction::SearchChanged(local_q));
            }
        });
    });

    ui.add_space(10.0);

    // Status filter pills with live counts
    ui.horizontal_wrapped(|ui| {
        let all_label = format!("All ({})", state.total_count);
        if theme::pill_button(ui, &all_label, state.status_filter.is_none()).clicked() {
            action = Some(LibraryUiAction::SelectStatusFilter(None));
        }

        for status in WatchStatus::ALL {
            let cnt = state.status_counts.get(&status).copied().unwrap_or(0);
            let label = format!("{} ({cnt})", status.as_str());
            if theme::pill_button(ui, &label, state.status_filter == Some(status)).clicked() {
                action = Some(LibraryUiAction::SelectStatusFilter(Some(status)));
            }
        }
    });

    ui.add_space(12.0);

    // Empty state
    if state.entries.is_empty() {
        ui.add_space(28.0);
        ui.vertical_centered(|ui| {
            let card_width = ui.available_width().min(500.0).max(260.0);
            egui::Frame::new()
                .fill(theme::BG_PANEL)
                .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                .corner_radius(CornerRadius::same(14))
                .inner_margin(Margin::same(24))
                .show(ui, |ui| {
                    ui.set_width(card_width);
                    let is_filtered =
                        state.status_filter.is_some() || !state.search_query.trim().is_empty();
                    let title = if is_filtered {
                        "No titles match your current library filter"
                    } else {
                        "Your CineVault library is empty"
                    };
                    let body = if is_filtered {
                        "Try choosing a different status tab or clearing the search box to see your saved titles."
                    } else {
                        "Browse Discover to find movies, web series, and anime, or import an existing CineVault JSON backup from Settings."
                    };

                    ui.label(
                        RichText::new(title)
                            .size(16.5)
                            .strong()
                            .color(theme::TEXT_PRIMARY),
                    );
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(body).size(13.0).color(theme::TEXT_MUTED),
                        )
                        .wrap(),
                    );
                    ui.add_space(14.0);
                    ui.horizontal_wrapped(|ui| {
                        if is_filtered {
                            let clear_btn = egui::Button::new(
                                RichText::new("Clear Filters").color(Color32::WHITE),
                            )
                            .fill(theme::PRIMARY);
                            if ui.add(clear_btn).clicked() {
                                action = Some(LibraryUiAction::ClearFilters);
                            }
                        } else {
                            let browse_btn = egui::Button::new(
                                RichText::new("Browse Discover")
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(theme::PRIMARY);
                            if ui.add(browse_btn).clicked() {
                                action = Some(LibraryUiAction::SwitchToDiscover);
                            }
                        }
                    });
                });
        });
        return action;
    }

    // Convert visible entries once for safe borrowing across deferred hover painting
    let card_items: Vec<crate::models::MediaItem> = state
        .entries
        .iter()
        .map(LibraryEntry::to_media_item)
        .collect();

    // Persist Library page hover state independently from Discover
    let hover_state_id = egui::Id::unique("library_hovered_card_id");
    let mut hovered_card_id = ui
        .ctx()
        .data(|d| d.get_temp::<Option<String>>(hover_state_id).unwrap_or(None));

    // Poster grid (matching Discover poster-only tiles & 1.06x deferred hover zoom)
    ScrollArea::vertical()
        .id_salt("library_grid_scroll")
        .hscroll(false)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(12.0);
            let grid_avail_w = (ui.available_width() - 20.0).max(174.0);
            let (cols, card_w) = if grid_avail_w >= DISCOVER_NARROW_BREAKPOINT {
                let (c, w, _) = discover_grid_layout(grid_avail_w);
                (c, w)
            } else {
                let c = ((grid_avail_w + TRENDING_SPACING) / (174.0 + TRENDING_SPACING))
                    .floor()
                    .max(1.0) as usize;
                let w = ((grid_avail_w - c.saturating_sub(1) as f32 * TRENDING_SPACING) / c as f32)
                    .clamp(142.0, 260.0);
                (c, w)
            };

            let mut deferred_cards: Vec<DeferredDiscoverCard<'_>> = Vec::new();
            let paired: Vec<(&LibraryEntry, &crate::models::MediaItem)> =
                state.entries.iter().zip(card_items.iter()).collect();

            ui.scope(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);

                for (row_idx, chunk) in paired.chunks(cols).enumerate() {
                    if row_idx > 0 {
                        ui.add_space(TRENDING_ROW_SPACING);
                    }
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                        ui.add_space(10.0);
                        for (col_idx, (entry, item)) in chunk.iter().enumerate() {
                            if col_idx > 0 {
                                ui.add_space(TRENDING_SPACING);
                            }
                            let salt = format!("lib_{}", entry.unique_key());
                            let watching_badge =
                                if entry.status == WatchStatus::Watching && entry.is_episodic() {
                                    let season = entry.current_season.max(1);
                                    let episode = entry.current_episode.max(0);
                                    let season_max = entry.max_episodes_for_season(season);
                                    let progress = if season_max > 0 {
                                        Some((episode as f32 / season_max as f32).clamp(0.0, 1.0))
                                    } else if entry.total_episodes > 0 {
                                        Some(
                                            (episode as f32 / entry.total_episodes as f32)
                                                .clamp(0.0, 1.0),
                                        )
                                    } else {
                                        None
                                    };
                                    Some(WatchingProgressBadge {
                                        label: format!("S{season}:E{episode}"),
                                        progress,
                                    })
                                } else {
                                    None
                                };
                            let (card_act, deferred) = layout_discover_poster_card_with_badge(
                                ui,
                                &salt,
                                card_w,
                                item,
                                Some(entry.status),
                                WatchPriority::from_i32(entry.watch_priority),
                                watching_badge,
                                &mut hovered_card_id,
                                image_cache,
                                runtime,
                                tx,
                            );
                            if matches!(card_act, Some(PosterCardAction::OpenDetails)) {
                                action = Some(LibraryUiAction::OpenDetails((*entry).clone()));
                            }
                            if let Some(d) = deferred {
                                deferred_cards.push(d);
                            }
                        }
                        ui.add_space(10.0);
                    });
                }
            });

            deferred_cards.sort_by(|a, b| a.hover_t.total_cmp(&b.hover_t));
            for d in deferred_cards {
                paint_discover_poster_card_visual_with_badge(
                    ui,
                    &d.id_salt,
                    d.base_rect,
                    d.item,
                    d.hover_t,
                    d.this_active,
                    d.watching_badge.as_ref(),
                    image_cache,
                    runtime,
                    tx,
                );
            }

            ui.add_space(20.0);
        });

    ui.ctx()
        .data_mut(|d| d.insert_temp(hover_state_id, hovered_card_id));

    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::MediaItem;
    use egui::{Pos2, RawInput, Rect, Shape};

    fn test_image_cache(name: &str) -> (ImageCache, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache = ImageCache::new(dir.clone()).unwrap();
        (cache, dir)
    }

    fn sample_entry(idx: i64, title: &str, media_type: &str, is_anime: bool) -> LibraryEntry {
        let item = MediaItem {
            imdb_id: format!("tt9500{idx:03}"),
            tmdb_id: idx,
            media_type: media_type.to_string(),
            is_anime,
            title: title.to_string(),
            original_title: title.to_string(),
            tagline: String::new(),
            overview: "A test entry.".to_string(),
            release_year: "2025".to_string(),
            poster_path: String::new(),
            backdrop_path: String::new(),
            imdb_rating: 8.6,
            tmdb_rating: 8.2,
            data_source: "IMDb".to_string(),
            genres: vec!["Sci-Fi".to_string()],
            runtime: 48,
            total_seasons: if media_type == "tv" || is_anime { 1 } else { 0 },
            total_episodes: if media_type == "tv" || is_anime { 10 } else { 0 },
            season_episode_counts: if media_type == "tv" || is_anime {
                vec![10]
            } else {
                Vec::new()
            },
            season_episode_runtimes: Vec::new(),
            cast: Vec::new(),
            trailer_url: None,
            watch_providers: None,
            rotten_tomatoes: None,
            metacritic_score: None,
        };
        let mut entry = item.to_library_entry(WatchStatus::Watching);
        entry.current_season = 1;
        entry.current_episode = 3;
        entry.watch_priority = WatchPriority::High.as_i32();
        entry
    }

    fn collect_card_rects(shapes: &[egui::epaint::ClippedShape]) -> Vec<Rect> {
        fn walk(shape: &Shape, out: &mut Vec<Rect>) {
            match shape {
                Shape::Vec(children) => {
                    for ch in children {
                        walk(ch, out);
                    }
                }
                Shape::Rect(rs)
                    if rs.fill == Color32::from_rgb(0x16, 0x1C, 0x29)
                        && rs.rect.width() > 140.0
                        && rs.rect.width() < 280.0 =>
                {
                    out.push(rs.rect);
                }
                Shape::Mesh(m)
                    if !m.vertices.is_empty()
                        && m.vertices[0].color == Color32::from_rgb(0x16, 0x1C, 0x29) =>
                {
                    let b = m.calc_bounds();
                    if b.width() > 140.0 && b.width() < 280.0 {
                        out.push(b);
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

    #[test]
    fn library_cards_are_poster_only_at_rest_and_zoom_on_hover_opening_details() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let (mut cache, dir) = test_image_cache("cinevault_lib_poster_only_test");
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();

        let entries = vec![
            sample_entry(1, "Severance", "tv", false),
            sample_entry(2, "Dune", "movie", false),
        ];
        let counts = HashMap::from([(WatchStatus::Watching, 2usize)]);

        let mut render = |time: f64, events: Vec<egui::Event>| {
            let mut act = None;
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 900.0))),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::new().fill(theme::BG_WINDOW))
                        .show(ui, |ui| {
                            act = render_library_view(
                                ui,
                                LibraryViewState {
                                    entries: &entries,
                                    status_filter: None,
                                    total_count: entries.len(),
                                    status_counts: &counts,
                                    search_query: "",
                                    sort: LibrarySort::DateAdded,
                                },
                                &mut cache,
                                &rt,
                                &tx,
                            );
                        });
                },
            );
            let rects = collect_card_rects(&out.shapes);
            let texts = collect_texts(&out.shapes);
            let shapes = out.shapes;
            out.textures_delta.clear();
            (rects, texts, shapes, act)
        };

        // 1. Resting state: pure 2:3 poster tiles with no card footer/badges/buttons
        let (rest_rects, rest_texts, _, _) = render(0.0, vec![]);
        assert_eq!(rest_rects.len(), 2);
        let left_base = rest_rects[0];
        let right_base = rest_rects[1];
        assert!(
            (left_base.height() - (left_base.width() * 1.5).round()).abs() < 1.0,
            "expected 2:3 ratio, got {left_base:?}"
        );
        for forbidden in [
            "Severance",
            "Dune",
            "2025",
            "★",
            "Web Series",
            "S1 • Ep",
            "+1 Ep",
            "Remove",
        ] {
            assert!(
                !rest_texts.iter().any(|t| t.contains(forbidden)),
                "resting library card leaked '{forbidden}': {rest_texts:?}"
            );
        }

        // 2. Hover left card and advance past 0.14s animation duration
        let hover_pos = left_base.center();
        let _ = render(1.0, vec![egui::Event::PointerMoved(hover_pos)]);
        let (hov_rects, hov_texts, hov_shapes, _) =
            render(1.3, vec![egui::Event::PointerMoved(hover_pos)]);
        assert_eq!(hov_rects.len(), 2);

        // Right neighbor stays fixed and paints underneath (first)
        assert!((hov_rects[0].left() - right_base.left()).abs() < 0.5);
        assert!((hov_rects[0].width() - right_base.width()).abs() < 0.5);

        // Hovered left card paints last (~1.06x enlarged around base center)
        let zoomed_left = hov_rects[1];
        assert!(
            (zoomed_left.width()
                - left_base.width() * crate::ui::poster_card::DISCOVER_HOVER_ZOOM_SCALE)
                .abs()
                < 1.5
        );
        assert!(
            (zoomed_left.center().x - left_base.center().x).abs() < 0.5
                && (zoomed_left.center().y - left_base.center().y).abs() < 0.5
        );
        assert!(hov_texts.iter().any(|t| t == "SEVERANCE"));
        assert!(hov_texts.iter().any(|t| t.contains("2025")));
        assert!(hov_texts.iter().any(|t| t.contains("★ 8.6")));

        let has_play_circle = hov_shapes.iter().any(|cs| {
            fn find_circle(s: &Shape) -> bool {
                match s {
                    Shape::Circle(c) => {
                        c.fill.r() >= 240 && c.fill.g() >= 240 && c.fill.b() >= 240 && c.radius >= 20.0
                    }
                    Shape::Vec(v) => v.iter().any(find_circle),
                    _ => false,
                }
            }
            find_circle(&cs.shape)
        });
        assert!(has_play_circle, "expected white play circle on hovered Library card");

        // 3. Clicking hovered card emits OpenDetails(Severance)
        let _ = render(
            1.35,
            vec![
                egui::Event::PointerMoved(hover_pos),
                egui::Event::PointerButton {
                    pos: hover_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        let (_, _, _, click_act) = render(
            1.40,
            vec![
                egui::Event::PointerMoved(hover_pos),
                egui::Event::PointerButton {
                    pos: hover_pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert!(matches!(
            click_act,
            Some(LibraryUiAction::OpenDetails(ref e)) if e.title == "Severance"
        ));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn library_grid_spacing_and_narrow_wrapping() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let (mut cache, dir) = test_image_cache("cinevault_lib_spacing_test");
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();

        let entries: Vec<LibraryEntry> = (1..=8)
            .map(|i| sample_entry(i, &format!("Title {i}"), "movie", false))
            .collect();
        let counts = HashMap::from([(WatchStatus::Watching, entries.len())]);

        let mut render_at = |win_w: f32, win_h: f32| -> Vec<Rect> {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(win_w, win_h))),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::new().fill(theme::BG_WINDOW))
                        .show(ui, |ui| {
                            let _ = render_library_view(
                                ui,
                                LibraryViewState {
                                    entries: &entries,
                                    status_filter: None,
                                    total_count: entries.len(),
                                    status_counts: &counts,
                                    search_query: "",
                                    sort: LibrarySort::DateAdded,
                                },
                                &mut cache,
                                &rt,
                                &tx,
                            );
                        });
                },
            );
            let rects = collect_card_rects(&out.shapes);
            out.textures_delta.clear();
            rects
        };

        // 1. At 1280px width: 6 cards in Row 1, 2 in Row 2, 24px col gap, 26px row gap
        let wide_rects = render_at(1280.0, 1200.0);
        assert_eq!(wide_rects.len(), 8);
        let col_gap = wide_rects[1].left() - wide_rects[0].right();
        let row_gap = wide_rects[6].top() - wide_rects[0].bottom();
        assert!(
            (col_gap - TRENDING_SPACING).abs() < 1.0,
            "expected ~24px horizontal gap, got {col_gap}"
        );
        assert!(
            (row_gap - TRENDING_ROW_SPACING).abs() < 1.0,
            "expected ~26px vertical gap, got {row_gap}"
        );
        assert!((wide_rects[0].top() - wide_rects[5].top()).abs() < 1.0);
        assert!(wide_rects[6].top() > wide_rects[0].bottom());

        // 2. Below 980px: wraps vertically into fewer columns with zero horizontal overflow
        let narrow_w = 820.0_f32;
        let narrow_rects = render_at(narrow_w, 1200.0);
        assert_eq!(narrow_rects.len(), 8);
        let row1_count = narrow_rects
            .iter()
            .filter(|r| (r.top() - narrow_rects[0].top()).abs() < 1.0)
            .count();
        assert!(row1_count < 6 && row1_count >= 1);
        for r in &narrow_rects {
            assert!(
                r.right() <= narrow_w - 8.0,
                "narrow library card overflowed right edge: {r:?}"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn watching_episodic_library_cards_render_notched_badge_and_progress_bar() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let (mut cache, dir) = test_image_cache("cinevault_lib_notched_badge_test");
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, _rx) = mpsc::channel();

        // 1. Qualifying Watching episodic show (S4:E13 of 24)
        let mut watching_show = sample_entry(1, "The Mentalist", "tv", false);
        watching_show.season_episode_counts = vec![23, 23, 24, 24];
        watching_show.total_seasons = 4;
        watching_show.total_episodes = 94;
        watching_show.current_season = 4;
        watching_show.current_episode = 13;
        watching_show.status = WatchStatus::Watching;

        // 2. Non-qualifying cards: Watching Movie + episodic shows with other statuses
        let watching_movie = sample_entry(2, "Dune", "movie", false);

        let mut completed_show = sample_entry(3, "Breaking Bad", "tv", false);
        completed_show.status = WatchStatus::Completed;
        completed_show.current_season = 5;
        completed_show.current_episode = 16;

        let mut later_show = sample_entry(4, "Andor", "tv", false);
        later_show.status = WatchStatus::WatchLater;

        let mut hold_show = sample_entry(5, "Dark", "tv", false);
        hold_show.status = WatchStatus::OnHold;

        let mut dropped_show = sample_entry(6, "Westworld", "tv", false);
        dropped_show.status = WatchStatus::Dropped;

        let entries = vec![
            watching_show,
            watching_movie,
            completed_show,
            later_show,
            hold_show,
            dropped_show,
        ];
        let counts = HashMap::from([
            (WatchStatus::Watching, 2usize),
            (WatchStatus::Completed, 1usize),
            (WatchStatus::WatchLater, 1usize),
            (WatchStatus::OnHold, 1usize),
            (WatchStatus::Dropped, 1usize),
        ]);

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

        let mut render = |time: f64, events: Vec<egui::Event>| {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 900.0))),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::new().fill(theme::BG_WINDOW))
                        .show(ui, |ui| {
                            let _ = render_library_view(
                                ui,
                                LibraryViewState {
                                    entries: &entries,
                                    status_filter: None,
                                    total_count: entries.len(),
                                    status_counts: &counts,
                                    search_query: "",
                                    sort: LibrarySort::DateAdded,
                                },
                                &mut cache,
                                &rt,
                                &tx,
                            );
                        });
                },
            );
            let card_rects = collect_card_rects(&out.shapes);
            let text_rects = collect_text_rects(&out.shapes);
            let shapes = out.shapes;
            out.textures_delta.clear();
            (card_rects, text_rects, shapes)
        };

        // At rest
        let (card_rects, text_rects, shapes) = render(0.0, vec![]);
        assert_eq!(card_rects.len(), 6);
        let show_rect = card_rects[0];
        let movie_rect = card_rects[1];

        // Only "S4:E13" renders (none of the non-qualifying cards emit any S...:E... badge)
        let ep_badges: Vec<_> = text_rects
            .iter()
            .filter(|(t, _)| t.starts_with('S') && t.contains(":E"))
            .collect();
        assert_eq!(ep_badges.len(), 1, "expected exactly 1 S:E badge, got {ep_badges:?}");
        assert_eq!(ep_badges[0].0, "S4:E13");
        let badge_rect = ep_badges[0].1;
        assert!(
            badge_rect.left() >= show_rect.left()
                && badge_rect.left() < show_rect.left() + 30.0
                && badge_rect.top() >= show_rect.top()
                && badge_rect.top() < show_rect.top() + 24.0,
            "badge {badge_rect:?} not in top-left notch of {show_rect:?}"
        );

        // Verify notched Shape::Mesh is used (and NO full un-notched #161C29 Rect covers the Watching show)
        let mut notched_bg_meshes = 0usize;
        let mut full_rect_on_show = false;
        let mut progress_fill_rect: Option<Rect> = None;
        let fill_color = Color32::from_rgba_unmultiplied(244, 246, 250, 238);
        fn inspect_shapes(
            s: &Shape,
            show_rect: Rect,
            fill_color: Color32,
            notched_bg_meshes: &mut usize,
            full_rect_on_show: &mut bool,
            progress_fill_rect: &mut Option<Rect>,
        ) {
            match s {
                Shape::Vec(v) => {
                    for ch in v {
                        inspect_shapes(
                            ch,
                            show_rect,
                            fill_color,
                            notched_bg_meshes,
                            full_rect_on_show,
                            progress_fill_rect,
                        );
                    }
                }
                Shape::Mesh(m) if !m.vertices.is_empty() => {
                    if m.vertices[0].color == Color32::from_rgb(0x16, 0x1C, 0x29) {
                        *notched_bg_meshes += 1;
                    } else if m.vertices[0].color == fill_color {
                        *progress_fill_rect = Some(m.calc_bounds());
                    }
                }
                Shape::Rect(rs)
                    if rs.fill == Color32::from_rgb(0x16, 0x1C, 0x29)
                        && (rs.rect.left() - show_rect.left()).abs() < 2.0
                        && (rs.rect.top() - show_rect.top()).abs() < 2.0 =>
                {
                    *full_rect_on_show = true;
                }
                _ => {}
            }
        }
        for cs in &shapes {
            inspect_shapes(
                &cs.shape,
                show_rect,
                fill_color,
                &mut notched_bg_meshes,
                &mut full_rect_on_show,
                &mut progress_fill_rect,
            );
        }
        assert_eq!(notched_bg_meshes, 1, "expected 1 notched background mesh for Watching show");
        assert!(!full_rect_on_show, "must not paint a full un-notched rect over Watching show");

        let p_rect = progress_fill_rect.expect("expected bottom season progress fill mesh");
        let expected_fill_w = show_rect.width() * (13.0 / 24.0);
        assert!(
            (p_rect.width() - expected_fill_w).abs() < 6.0,
            "progress width {} != expected ~{}",
            p_rect.width(),
            expected_fill_w
        );
        assert!((p_rect.bottom() - show_rect.bottom()).abs() < 2.0);

        // Hover Watching show and advance past 0.14s -> zooms ~1.06x, keeps S4:E13, reveals overlay
        let hover_pos = show_rect.center();
        let _ = render(1.0, vec![egui::Event::PointerMoved(hover_pos)]);
        let (hov_rects, hov_text_rects, hov_shapes) =
            render(1.3, vec![egui::Event::PointerMoved(hover_pos)]);
        assert_eq!(hov_rects.len(), 6);
        assert!((hov_rects[0].left() - movie_rect.left()).abs() < 0.5);
        let zoomed_show = hov_rects[5];
        assert!(
            (zoomed_show.width()
                - show_rect.width() * crate::ui::poster_card::DISCOVER_HOVER_ZOOM_SCALE)
                .abs()
                < 1.5
        );
        assert!(hov_text_rects.iter().any(|(t, _)| t == "S4:E13"));
        assert!(hov_text_rects.iter().any(|(t, _)| t == "THE MENTALIST"));
        assert!(hov_text_rects.iter().any(|(t, _)| t.contains("2025")));
        assert!(hov_text_rects.iter().any(|(t, _)| t.contains("★ 8.6")));

        let has_play_circle = hov_shapes.iter().any(|cs| {
            fn find_circle(s: &Shape) -> bool {
                match s {
                    Shape::Circle(c) => {
                        c.fill.r() >= 240 && c.fill.g() >= 240 && c.fill.b() >= 240 && c.radius >= 20.0
                    }
                    Shape::Vec(v) => v.iter().any(find_circle),
                    _ => false,
                }
            }
            find_circle(&cs.shape)
        });
        assert!(has_play_circle, "expected white play circle on hovered Watching card");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
