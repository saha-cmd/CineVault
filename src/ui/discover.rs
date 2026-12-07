use crate::db::LibraryStatusIndex;
use crate::image_cache::ImageCache;
use crate::models::{AppEvent, MediaCategory, MediaItem, WatchStatus};
use crate::ui::poster_card::{
    draw_poster_card, grid_columns, PosterCardAction, PosterCardMode, SPACING,
};
use crate::ui::theme;
use egui::{Align, Color32, CornerRadius, Layout, Margin, RichText, ScrollArea, Stroke};
use std::sync::mpsc;

pub enum DiscoverUiAction {
    Refresh,
    LoadMore,
    OpenSettings,
    SwitchToLibrary,
    OpenDetails(MediaItem),
    SetStatus(MediaItem, WatchStatus),
}

pub struct DiscoverViewState<'a> {
    pub category: MediaCategory,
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
            match state.category {
                MediaCategory::All => "Trending This Week".to_string(),
                MediaCategory::Movies => "Popular Movies".to_string(),
                MediaCategory::WebSeries => "Popular Web Series".to_string(),
                MediaCategory::Anime => "Popular Anime".to_string(),
            }
        } else {
            format!(
                "Search: \"{}\" · {}",
                state.active_query.trim(),
                state.category.label()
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

    // Content body
    if state.is_loading && state.items.is_empty() {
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

    if state.items.is_empty() && state.error_message.is_none() {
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

                for chunk in state.items.chunks(cols) {
                    ui.horizontal_top(|ui| {
                        for item in chunk {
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

            if state.page < state.total_pages && !state.items.is_empty() {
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
