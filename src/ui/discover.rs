use crate::db::LibraryStatusIndex;
use crate::image_cache::ImageCache;
use crate::models::{AppEvent, MediaCategory, MediaGenre, MediaItem, WatchStatus};
use crate::ui::poster_card::{
    draw_poster_card, grid_columns, PosterCardAction, PosterCardMode, SPACING,
};
use crate::ui::theme;
use egui::{Align, Color32, CornerRadius, Layout, Margin, RichText, ScrollArea, Stroke};
use std::sync::mpsc;

pub enum DiscoverUiAction {
    Refresh,
    LoadMore,
    ClearGenre,
    OpenSettings,
    SwitchToLibrary,
    OpenDetails(MediaItem),
    SetStatus(MediaItem, WatchStatus),
}

pub struct DiscoverViewState<'a> {
    pub category: MediaCategory,
    pub selected_genre: MediaGenre,
    pub active_query: &'a str,
    pub items: &'a [MediaItem],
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

    // Header row
    ui.horizontal(|ui| {
        let heading = if state.active_query.trim().is_empty() {
            if state.selected_genre == MediaGenre::All {
                match state.category {
                    MediaCategory::All => "Trending This Week".to_string(),
                    MediaCategory::Movies => "Popular Movies".to_string(),
                    MediaCategory::WebSeries => "Popular Web Series".to_string(),
                    MediaCategory::Anime => "Popular Anime".to_string(),
                }
            } else {
                let genre_label = state.selected_genre.label();
                match state.category {
                    MediaCategory::All => format!("Trending · {genre_label}"),
                    MediaCategory::Movies => format!("Trending Movies · {genre_label}"),
                    MediaCategory::WebSeries => format!("Web Series · {genre_label}"),
                    MediaCategory::Anime => format!("Anime · {genre_label}"),
                }
            }
        } else if state.selected_genre == MediaGenre::All {
            format!(
                "Search: \"{}\" · {}",
                state.active_query.trim(),
                state.category.label()
            )
        } else {
            format!(
                "Results for '{}' · {} · {}",
                state.active_query.trim(),
                state.category.label(),
                state.selected_genre.label()
            )
        };

        ui.label(
            RichText::new(heading)
                .size(20.0)
                .strong()
                .color(theme::TEXT_PRIMARY),
        );

        if state.is_loading {
            ui.add_space(6.0);
            ui.spinner();
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let refresh_btn = egui::Button::new(
                RichText::new("↻ Refresh")
                    .size(13.0)
                    .color(theme::TEXT_PRIMARY),
            )
            .fill(theme::BG_CARD)
            .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE));

            if ui.add_enabled(!state.is_loading, refresh_btn).clicked() {
                action = Some(DiscoverUiAction::Refresh);
            }

            if state.selected_genre != MediaGenre::All {
                let clear_btn = egui::Button::new(
                    RichText::new("Clear Genre")
                        .size(12.5)
                        .color(theme::TEXT_MUTED),
                )
                .fill(theme::BG_CARD)
                .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE));
                if ui.add(clear_btn).clicked() {
                    action = Some(DiscoverUiAction::ClearGenre);
                }
            }
        });
    });

    ui.add_space(10.0);

    // Non-clipping Error Banner
    if let Some(err) = state.error_message {
        egui::Frame::new()
            .fill(Color32::from_rgb(0x2D, 0x16, 0x1B))
            .stroke(Stroke::new(1.0, Color32::from_rgb(0x99, 0x1B, 0x1B)))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(
                    egui::Label::new(
                        RichText::new(err).size(13.0).color(theme::TEXT_DANGER),
                    )
                    .wrap(),
                );
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Retry").clicked() {
                        action = Some(DiscoverUiAction::Refresh);
                    }
                    if ui.button("Open Settings").clicked() {
                        action = Some(DiscoverUiAction::OpenSettings);
                    }
                    if ui.button("Open My Library").clicked() {
                        action = Some(DiscoverUiAction::SwitchToLibrary);
                    }
                });
            });
        ui.add_space(12.0);
    }

    let visible_items: Vec<&MediaItem> = state
        .items
        .iter()
        .filter(|item| !state.library_statuses.is_completed(item))
        .collect();

    // Content body
    if state.is_loading && visible_items.is_empty() {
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

    if visible_items.is_empty() && state.error_message.is_none() {
        ui.add_space(24.0);
        ui.vertical_centered(|ui| {
            egui::Frame::new()
                .fill(theme::BG_PANEL)
                .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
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
                    if state.page < state.total_pages {
                        ui.add_space(12.0);
                        let btn = egui::Button::new(
                            RichText::new("Load More Titles")
                                .size(13.5)
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(theme::PRIMARY)
                        .min_size(egui::vec2(170.0, 34.0));
                        if ui.add(btn).clicked() {
                            action = Some(DiscoverUiAction::LoadMore);
                        }
                    }
                });
        });
        return action;
    }

    ScrollArea::vertical()
        .id_salt("discover_grid_scroll")
        .hscroll(false)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let cols = grid_columns(ui.available_width());
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(SPACING, SPACING);

                for chunk in visible_items.chunks(cols) {
                    ui.horizontal_top(|ui| {
                        for &item in chunk {
                            let saved_status = state.library_statuses.get_for_item(item);
                            let salt = format!("disc_{}", item.unique_key());
                            if let Some(card_act) = draw_poster_card(
                                ui,
                                &salt,
                                PosterCardMode::Discover { item, saved_status },
                                image_cache,
                                runtime,
                                tx,
                            ) {
                                match card_act {
                                    PosterCardAction::OpenDetails => {
                                        action = Some(DiscoverUiAction::OpenDetails(item.clone()));
                                    }
                                    PosterCardAction::SetStatus(st) => {
                                        action =
                                            Some(DiscoverUiAction::SetStatus(item.clone(), st));
                                    }
                                    _ => {}
                                }
                            }
                        }
                    });
                }
            });

            if state.page < state.total_pages && !visible_items.is_empty() {
                ui.add_space(16.0);
                ui.vertical_centered(|ui| {
                    if state.is_loading_more {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(
                                RichText::new("Loading more titles...")
                                    .color(theme::TEXT_MUTED),
                            );
                        });
                    } else {
                        let btn = egui::Button::new(
                            RichText::new("Load More Titles")
                                .size(14.0)
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(theme::PRIMARY)
                        .min_size(egui::vec2(190.0, 36.0));
                        if ui.add(btn).clicked() {
                            action = Some(DiscoverUiAction::LoadMore);
                        }
                    }
                });
            }

            ui.add_space(16.0);
        });

    action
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
                Shape::Text(ts) => {
                    if !ts.galley.text().is_empty() {
                        out.push(ts.galley.text().to_string());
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

    fn sample_item(imdb_id: &str, media_type: &str, is_anime: bool, title: &str) -> MediaItem {
        MediaItem {
            imdb_id: imdb_id.to_string(),
            tmdb_id: 0,
            media_type: media_type.to_string(),
            is_anime,
            title: title.to_string(),
            original_title: title.to_string(),
            tagline: String::new(),
            overview: String::new(),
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
    fn discover_hides_completed_movie_series_and_anime_and_shows_remaining() {
        let items = vec![
            sample_item("tt1000001", "movie", false, "Completed Movie"),
            sample_item("tt1000002", "tv", false, "Completed Series"),
            sample_item("tt1000003", "tv", true, "Completed Anime"),
            sample_item("tt1000004", "movie", false, "Watching Movie"),
            sample_item("tt1000005", "tv", false, "Unwatched Series"),
            sample_item("tt1000006", "tv", true, "Plan Anime"),
        ];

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

        let mut out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 900.0))),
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

        assert!(!rendered_texts.iter().any(|t| t == "Completed Movie"));
        assert!(!rendered_texts.iter().any(|t| t == "Completed Series"));
        assert!(!rendered_texts.iter().any(|t| t == "Completed Anime"));
        assert!(rendered_texts.iter().any(|t| t == "Watching Movie"));
        assert!(rendered_texts.iter().any(|t| t == "Unwatched Series"));
        assert!(rendered_texts.iter().any(|t| t == "Plan Anime"));

        // Verify genre heading & Clear Genre button when selected_genre != All
        let mut genre_out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 900.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    render_discover_view(
                        ui,
                        DiscoverViewState {
                            category: MediaCategory::Movies,
                            selected_genre: MediaGenre::SciFi,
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
            },
        );
        let genre_texts = collect_texts(&genre_out.shapes);
        genre_out.textures_delta.clear();
        assert!(genre_texts.iter().any(|t| t == "Trending Movies · Sci-Fi"));
        assert!(genre_texts.iter().any(|t| t == "Clear Genre"));

        let _ = std::fs::remove_dir_all(&cache_dir);
    }
}
