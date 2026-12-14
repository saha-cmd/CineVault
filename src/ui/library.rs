use crate::image_cache::ImageCache;
use crate::models::{AppEvent, LibraryEntry, LibrarySort, WatchPriority, WatchStatus};
use crate::ui::poster_card::{
    draw_poster_card, grid_columns, PosterCardAction, PosterCardMode, SPACING,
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
    SetStatus {
        imdb_id: String,
        tmdb_id: i64,
        media_type: String,
        status: WatchStatus,
    },
    SetWatchPriority {
        imdb_id: String,
        tmdb_id: i64,
        media_type: String,
        priority: WatchPriority,
    },
    IncrementEpisode {
        imdb_id: String,
        tmdb_id: i64,
        media_type: String,
    },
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

    // Poster grid
    ScrollArea::vertical()
        .id_salt("library_grid_scroll")
        .hscroll(false)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let cols = grid_columns(ui.available_width());
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(SPACING, SPACING);

                for chunk in state.entries.chunks(cols) {
                    ui.horizontal_top(|ui| {
                        for entry in chunk {
                            let salt = format!("lib_{}", entry.unique_key());
                            if let Some(card_act) = draw_poster_card(
                                ui,
                                &salt,
                                PosterCardMode::Library { entry },
                                image_cache,
                                runtime,
                                tx,
                            ) {
                                match card_act {
                                    PosterCardAction::OpenDetails => {
                                        action = Some(LibraryUiAction::OpenDetails(entry.clone()));
                                    }
                                    PosterCardAction::SetStatus(st) => {
                                        action = Some(LibraryUiAction::SetStatus {
                                            imdb_id: entry.imdb_id.clone(),
                                            tmdb_id: entry.tmdb_id,
                                            media_type: entry.media_type.clone(),
                                            status: st,
                                        });
                                    }
                                    PosterCardAction::SetWatchPriority(p) => {
                                        action = Some(LibraryUiAction::SetWatchPriority {
                                            imdb_id: entry.imdb_id.clone(),
                                            tmdb_id: entry.tmdb_id,
                                            media_type: entry.media_type.clone(),
                                            priority: p,
                                        });
                                    }
                                    PosterCardAction::IncrementEpisode => {
                                        action = Some(LibraryUiAction::IncrementEpisode {
                                            imdb_id: entry.imdb_id.clone(),
                                            tmdb_id: entry.tmdb_id,
                                            media_type: entry.media_type.clone(),
                                        });
                                    }
                                    PosterCardAction::RemoveFromLibrary => {
                                        action = Some(LibraryUiAction::RemoveEntry {
                                            imdb_id: entry.imdb_id.clone(),
                                            tmdb_id: entry.tmdb_id,
                                            media_type: entry.media_type.clone(),
                                        });
                                    }
                                }
                            }
                        }
                    });
                }
            });

            ui.add_space(16.0);
        });

    action
}
