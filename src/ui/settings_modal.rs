use crate::config::{AppConfig, REGIONS};
use crate::ui::theme;
use crate::updater::{current_version, ReleaseInfo, UpdateStatus};
use egui::{
    vec2, Align, Align2, Color32, CornerRadius, CursorIcon, Key, Layout, Margin, Order, Pos2,
    RichText, Sense, Stroke, StrokeKind,
};

pub struct SettingsModalState {
    pub developer_mode: bool,
    pub omdb_key_input: String,
    pub show_omdb_key: bool,
    pub api_key_input: String,
    pub show_api_key: bool,
    pub selected_region: String,
    pub google_client_id_input: String,
    pub show_google_client_id: bool,
    pub google_client_secret_input: String,
    pub show_google_client_secret: bool,
    pub google_drive_auto_sync: bool,
    pub drive_connected: bool,
    pub drive_connecting: bool,
    pub drive_syncing: bool,
    pub drive_last_synced: Option<String>,
    pub drive_account_email: Option<String>,
    pub drive_error: Option<String>,
    pub cache_file_count: usize,
    pub cache_bytes: u64,
    pub error_message: Option<String>,
}

impl SettingsModalState {
    pub fn new(config: &AppConfig, cache_file_count: usize, cache_bytes: u64) -> Self {
        Self {
            developer_mode: config.developer_mode,
            omdb_key_input: config.omdb_api_key.clone(),
            show_omdb_key: false,
            api_key_input: config.tmdb_api_key.clone(),
            show_api_key: false,
            selected_region: config.region.clone(),
            google_client_id_input: config.google_client_id.clone(),
            show_google_client_id: false,
            google_client_secret_input: config.google_client_secret.clone(),
            show_google_client_secret: false,
            google_drive_auto_sync: config.google_drive_auto_sync,
            drive_connected: config.google_tokens_path.exists(),
            drive_connecting: false,
            drive_syncing: false,
            drive_last_synced: None,
            drive_account_email: None,
            drive_error: None,
            cache_file_count,
            cache_bytes,
            error_message: None,
        }
    }
}

pub enum SettingsModalAction {
    Close,
    Save {
        tmdb_api_key: String,
        omdb_api_key: String,
        region: String,
        developer_mode: bool,
        google_client_id: String,
        google_client_secret: String,
        google_drive_auto_sync: bool,
    },
    ConnectGoogleDrive {
        google_client_id: String,
        google_client_secret: String,
        google_drive_auto_sync: bool,
    },
    SyncGoogleDriveNow,
    DisconnectGoogleDrive,
    ExportJson,
    ImportJson,
    ClearImageCache,
    CheckForUpdates,
    DownloadUpdate(ReleaseInfo),
    InstallUpdate,
}

pub fn render_settings_modal(
    ctx: &egui::Context,
    state: &mut SettingsModalState,
    config: &AppConfig,
    update_status: &UpdateStatus,
    last_update_check: Option<&str>,
    is_portable: bool,
) -> Option<SettingsModalAction> {
    let mut action: Option<SettingsModalAction> = None;

    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        return Some(SettingsModalAction::Close);
    }

    let screen = ctx.viewport_rect();

    // Backdrop dimmer
    egui::Area::new(egui::Id::unique("settings_modal_backdrop"))
        .order(Order::Middle)
        .fixed_pos(Pos2::ZERO)
        .show(ctx, |ui| {
            let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(
                rect,
                CornerRadius::ZERO,
                Color32::from_rgba_unmultiplied(6, 9, 14, 155),
            );
            if resp.clicked() {
                action = Some(SettingsModalAction::Close);
            }
        });

    let modal_w = (screen.width() - 80.0).clamp(460.0, 620.0);
    let scroll_max_h = (screen.height() - 96.0).max(320.0);

    egui::Window::new("settings_modal_window")
        .order(Order::Foreground)
        .interactable(true)
        .title_bar(false)
        .collapsible(false)
        .auto_sized()
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .min_width(modal_w)
        .max_width(modal_w)
        .frame(
            egui::Frame::new()
                .fill(theme::BG_PANEL)
                .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                .corner_radius(CornerRadius::same(14))
                .inner_margin(Margin::same(16)),
        )
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Settings")
                        .size(20.0)
                        .strong()
                        .color(theme::TEXT_PRIMARY),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("✕").clicked() {
                        action = Some(SettingsModalAction::Close);
                    }
                });
            });

            ui.add_space(10.0);
            ui.separator();
            ui.add_space(10.0);

            egui::ScrollArea::vertical()
                .id_salt("settings_modal_scroll")
                .max_height(scroll_max_h)
                .show(ui, |ui| {
                    // Section 0: Application Updates
                    render_updates_card(
                        ui,
                        update_status,
                        last_update_check,
                        is_portable,
                        &mut action,
                    );

                    ui.add_space(12.0);

                    // Section 0a: Library Backup & Streaming Region
                    egui::Frame::new()
                        .fill(theme::BG_CARD)
                        .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::same(12))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new("Library Backup & Region")
                                    .size(14.0)
                                    .strong()
                                    .color(theme::TEXT_PRIMARY),
                            );
                            ui.add_space(4.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(
                                        "Export or restore your library JSON backup and configure your regional streaming catalog.",
                                    )
                                    .size(11.5)
                                    .color(theme::TEXT_MUTED),
                                )
                                .wrap(),
                            );
                            ui.add_space(8.0);

                            ui.horizontal_wrapped(|ui| {
                                if ui.button("Export JSON").clicked() {
                                    action = Some(SettingsModalAction::ExportJson);
                                }
                                if ui.button("Import JSON").clicked() {
                                    action = Some(SettingsModalAction::ImportJson);
                                }
                            });

                            ui.add_space(10.0);

                            ui.label(
                                RichText::new("Streaming Region (Where to Watch)")
                                    .size(12.5)
                                    .strong()
                                    .color(theme::TEXT_PRIMARY),
                            );
                            ui.add_space(4.0);

                            let selected_label = REGIONS
                                .iter()
                                .find(|(code, _)| *code == state.selected_region)
                                .map(|(code, name)| format!("{code} — {name}"))
                                .unwrap_or_else(|| state.selected_region.clone());

                            egui::ComboBox::from_id_salt("settings_region_combo")
                                .width(260.0)
                                .selected_text(selected_label)
                                .show_ui(ui, |ui| {
                                    for (code, name) in REGIONS {
                                        let label = format!("{code} — {name}");
                                        ui.selectable_value(
                                            &mut state.selected_region,
                                            (*code).to_string(),
                                            label,
                                        );
                                    }
                                });
                        });

                    ui.add_space(12.0);

                    // Section 0b-drive: Google Drive Cross-Device Sync
                    render_google_drive_card(ui, state, &mut action);

                    ui.add_space(12.0);

                    // Section 0b: Developer Options Toggle Switch
                    egui::Frame::new()
                        .fill(theme::BG_CARD)
                        .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::same(12))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let row_w = ui.available_width();
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.set_max_width((row_w - 58.0).max(160.0));
                                    ui.label(
                                        RichText::new("Developer Options")
                                            .size(14.0)
                                            .strong()
                                            .color(theme::TEXT_PRIMARY),
                                    );
                                    ui.add_space(2.0);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(
                                                "Show IMDb / OMDb / TMDB API key inputs and streaming region overrides",
                                            )
                                            .size(11.5)
                                            .color(theme::TEXT_MUTED),
                                        )
                                        .wrap(),
                                    );
                                });

                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let (track_rect, toggle_resp) =
                                        ui.allocate_exact_size(vec2(44.0, 24.0), Sense::click());
                                    let toggle_resp =
                                        toggle_resp.on_hover_cursor(CursorIcon::PointingHand);
                                    if toggle_resp.clicked() {
                                        state.developer_mode = !state.developer_mode;
                                    }

                                    let (track_fill, track_stroke) = if state.developer_mode {
                                        (theme::PRIMARY, Stroke::NONE)
                                    } else {
                                        (
                                            Color32::from_rgb(0x23, 0x2B, 0x38),
                                            Stroke::new(1.0, Color32::from_rgb(0x33, 0x41, 0x55)),
                                        )
                                    };
                                    ui.painter().rect(
                                        track_rect,
                                        CornerRadius::same(12),
                                        track_fill,
                                        track_stroke,
                                        StrokeKind::Inside,
                                    );

                                    let thumb_x = if state.developer_mode {
                                        track_rect.right() - 12.0
                                    } else {
                                        track_rect.left() + 12.0
                                    };
                                    ui.painter().circle_filled(
                                        Pos2::new(thumb_x, track_rect.center().y),
                                        8.5,
                                        Color32::WHITE,
                                    );
                                });
                            });
                        });

                    if state.developer_mode {
                        ui.add_space(12.0);

                        // Section 1: Primary Database: IMDb
                        egui::Frame::new()
                            .fill(theme::BG_CARD)
                            .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::same(12))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new("IMDb (Primary Database)")
                                            .size(14.0)
                                            .strong()
                                            .color(theme::TEXT_PRIMARY),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        theme::draw_badge(
                                            ui,
                                            "ACTIVE",
                                            Color32::from_rgb(0x13, 0x4E, 0x4A),
                                            theme::TEXT_SUCCESS,
                                        );
                                    });
                                });
                                ui.add_space(4.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new("Active (No API Key Required)")
                                            .size(12.0)
                                            .color(theme::TEXT_SUCCESS),
                                    )
                                    .wrap(),
                                );
                                ui.add_space(8.0);

                                ui.label(
                                    RichText::new("Optional OMDb API Key")
                                        .size(12.5)
                                        .strong()
                                        .color(theme::TEXT_PRIMARY),
                                );
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    let toggle_w = 64.0;
                                    let input_w = (ui.available_width() - toggle_w - 8.0).max(140.0);
                                    ui.add(
                                        egui::TextEdit::singleline(&mut state.omdb_key_input)
                                            .password(!state.show_omdb_key)
                                            .desired_width(input_w)
                                            .hint_text("Optional OMDb key for full plot, cast & Rotten Tomatoes"),
                                    );
                                    let toggle_label =
                                        if state.show_omdb_key { "Hide" } else { "Show" };
                                    if ui
                                        .add_sized(
                                            vec2(toggle_w, 26.0),
                                            egui::Button::new(toggle_label),
                                        )
                                        .clicked()
                                    {
                                        state.show_omdb_key = !state.show_omdb_key;
                                    }
                                });
                            });

                        ui.add_space(12.0);

                        // Section 2: Secondary Database: TMDB
                        egui::Frame::new()
                            .fill(theme::BG_CARD)
                            .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::same(12))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new("TMDB (Fallback & Media Assets Only)")
                                            .size(14.0)
                                            .strong()
                                            .color(theme::TEXT_PRIMARY),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        let (bg, fg, lbl) = if state.api_key_input.trim().is_empty() {
                                            (
                                                Color32::from_rgb(0x23, 0x2B, 0x38),
                                                theme::TEXT_MUTED,
                                                "OPTIONAL",
                                            )
                                        } else {
                                            (
                                                Color32::from_rgb(0x1E, 0x3A, 0x8A),
                                                theme::BADGE_MOVIE_FG,
                                                "CONFIGURED",
                                            )
                                        };
                                        theme::draw_badge(ui, lbl, bg, fg);
                                    });
                                });
                                ui.add_space(4.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(
                                            "Optional API key (v3 or v4 token) for widescreen backdrops, official trailers, regional streaming providers, cast photos, and search/discover fallback.",
                                        )
                                        .size(11.5)
                                        .color(theme::TEXT_MUTED),
                                    )
                                    .wrap(),
                                );
                                ui.add_space(8.0);

                                ui.label(
                                    RichText::new("TMDB API Key (Optional)")
                                        .size(12.5)
                                        .strong()
                                        .color(theme::TEXT_PRIMARY),
                                );
                                ui.add_space(4.0);

                                ui.horizontal(|ui| {
                                    let toggle_w = 64.0;
                                    let input_w = (ui.available_width() - toggle_w - 8.0).max(140.0);
                                    ui.add(
                                        egui::TextEdit::singleline(&mut state.api_key_input)
                                            .password(!state.show_api_key)
                                            .desired_width(input_w)
                                            .hint_text("Enter TMDB v3 key or v4 JWT bearer token"),
                                    );

                                    let toggle_label =
                                        if state.show_api_key { "Hide" } else { "Show" };
                                    if ui
                                        .add_sized(
                                            vec2(toggle_w, 26.0),
                                            egui::Button::new(toggle_label),
                                        )
                                        .clicked()
                                    {
                                        state.show_api_key = !state.show_api_key;
                                    }
                                });
                            });
                    }

                    ui.add_space(12.0);

                    // Paths
                    ui.label(
                        RichText::new("Storage Paths")
                            .size(13.0)
                            .strong()
                            .color(theme::TEXT_PRIMARY),
                    );
                    ui.add_space(4.0);

                    egui::Frame::new()
                        .fill(theme::BG_CARD)
                        .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!(".env: {}", config.env_path.display()))
                                        .size(12.0)
                                        .color(theme::TEXT_MUTED),
                                )
                                .wrap(),
                            );
                            ui.add_space(3.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("SQLite DB: {}", config.db_path.display()))
                                        .size(12.0)
                                        .color(theme::TEXT_MUTED),
                                )
                                .wrap(),
                            );
                        });

                    ui.add_space(12.0);

                    // Disk Image Cache Stats + Clear button
                    ui.label(
                        RichText::new("Disk Image Cache")
                            .size(13.0)
                            .strong()
                            .color(theme::TEXT_PRIMARY),
                    );
                    ui.add_space(4.0);

                    ui.horizontal(|ui| {
                        let mb = state.cache_bytes as f64 / (1024.0 * 1024.0);
                        ui.label(
                            RichText::new(format!(
                                "{} cached files · {:.2} MB",
                                state.cache_file_count, mb
                            ))
                            .size(12.5)
                            .color(theme::TEXT_MUTED),
                        );

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let clear_btn = egui::Button::new(
                                RichText::new("Clear Image Cache")
                                    .size(12.5)
                                    .color(theme::TEXT_DANGER),
                            )
                            .fill(Color32::from_rgb(0x29, 0x16, 0x1B))
                            .stroke(Stroke::new(1.0, Color32::from_rgb(0x7F, 0x1D, 0x1D)));
                            if ui.add(clear_btn).clicked() {
                                action = Some(SettingsModalAction::ClearImageCache);
                            }
                        });
                    });
                    if let Some(ref err) = state.error_message {
                        ui.add_space(8.0);
                        ui.add(
                            egui::Label::new(RichText::new(err).size(12.5).color(theme::TEXT_DANGER))
                                .wrap(),
                        );
                    }

                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let save_btn = egui::Button::new(
                                RichText::new("Save Settings")
                                    .strong()
                                    .color(theme::PRIMARY_TEXT),
                            )
                            .fill(theme::PRIMARY)
                            .min_size(vec2(124.0, 34.0));
                            if ui.add(save_btn).clicked() {
                                action = Some(SettingsModalAction::Save {
                                    tmdb_api_key: state.api_key_input.clone(),
                                    omdb_api_key: state.omdb_key_input.clone(),
                                    region: state.selected_region.clone(),
                                    developer_mode: state.developer_mode,
                                    google_client_id: state.google_client_id_input.clone(),
                                    google_client_secret: state.google_client_secret_input.clone(),
                                    google_drive_auto_sync: state.google_drive_auto_sync,
                                });
                            }

                            if ui
                                .add_sized(vec2(90.0, 34.0), egui::Button::new("Cancel"))
                                .clicked()
                            {
                                action = Some(SettingsModalAction::Close);
                            }
                        });
                    });
                });
        });

    action
}

fn draw_toggle_switch(ui: &mut egui::Ui, value: &mut bool) {
    let (track_rect, toggle_resp) = ui.allocate_exact_size(vec2(44.0, 24.0), Sense::click());
    let toggle_resp = toggle_resp.on_hover_cursor(CursorIcon::PointingHand);
    if toggle_resp.clicked() {
        *value = !*value;
    }

    let (track_fill, track_stroke) = if *value {
        (theme::PRIMARY, Stroke::NONE)
    } else {
        (
            Color32::from_rgb(0x23, 0x2B, 0x38),
            Stroke::new(1.0, Color32::from_rgb(0x33, 0x41, 0x55)),
        )
    };
    ui.painter().rect(
        track_rect,
        CornerRadius::same(12),
        track_fill,
        track_stroke,
        StrokeKind::Inside,
    );

    let thumb_x = if *value {
        track_rect.right() - 12.0
    } else {
        track_rect.left() + 12.0
    };
    ui.painter().circle_filled(
        Pos2::new(thumb_x, track_rect.center().y),
        8.5,
        Color32::WHITE,
    );
}

fn render_google_drive_card(
    ui: &mut egui::Ui,
    state: &mut SettingsModalState,
    action: &mut Option<SettingsModalAction>,
) {
    egui::Frame::new()
        .fill(theme::BG_CARD)
        .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Google Drive Cross-Device Sync")
                        .size(14.0)
                        .strong()
                        .color(theme::TEXT_PRIMARY),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (bg, fg, lbl) = if state.drive_connected {
                        (
                            Color32::from_rgb(0x13, 0x4E, 0x4A),
                            theme::TEXT_SUCCESS,
                            "Connected",
                        )
                    } else {
                        (
                            Color32::from_rgb(0x23, 0x2B, 0x38),
                            theme::TEXT_MUTED,
                            "Not Connected",
                        )
                    };
                    theme::draw_badge(ui, lbl, bg, fg);
                });
            });

            ui.add_space(4.0);
            let status_line = if state.drive_connected {
                let acct = state
                    .drive_account_email
                    .as_deref()
                    .filter(|s| !s.trim().is_empty());
                let synced = state
                    .drive_last_synced
                    .as_deref()
                    .filter(|s| !s.trim().is_empty());
                match (acct, synced) {
                    (Some(email), Some(ts)) => {
                        format!("Signed in as {email} · Last synced: {ts}")
                    }
                    (Some(email), None) => format!("Signed in as {email} · Ready to sync"),
                    (None, Some(ts)) => format!("Last synced: {ts}"),
                    (None, None) => {
                        "Syncs CineVault/cinevault_library.json across devices.".to_string()
                    }
                }
            } else {
                "Sync your personal watchlist JSON (CineVault/cinevault_library.json) across desktop and mobile via Google Drive.".to_string()
            };
            ui.add(
                egui::Label::new(
                    RichText::new(status_line)
                        .size(11.5)
                        .color(theme::TEXT_MUTED),
                )
                .wrap(),
            );
            ui.add_space(8.0);

            ui.label(
                RichText::new("Google OAuth Client ID")
                    .size(12.5)
                    .strong()
                    .color(theme::TEXT_PRIMARY),
            );
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let toggle_w = 64.0;
                let input_w = (ui.available_width() - toggle_w - 8.0).max(140.0);
                ui.add(
                    egui::TextEdit::singleline(&mut state.google_client_id_input)
                        .password(!state.show_google_client_id)
                        .desired_width(input_w)
                        .hint_text("Desktop OAuth Client ID (.apps.googleusercontent.com)"),
                );
                let toggle_label = if state.show_google_client_id {
                    "Hide"
                } else {
                    "Show"
                };
                if ui
                    .add_sized(vec2(toggle_w, 26.0), egui::Button::new(toggle_label))
                    .clicked()
                {
                    state.show_google_client_id = !state.show_google_client_id;
                }
            });

            ui.add_space(8.0);

            ui.label(
                RichText::new("Google OAuth Client Secret")
                    .size(12.5)
                    .strong()
                    .color(theme::TEXT_PRIMARY),
            );
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let toggle_w = 64.0;
                let input_w = (ui.available_width() - toggle_w - 8.0).max(140.0);
                ui.add(
                    egui::TextEdit::singleline(&mut state.google_client_secret_input)
                        .password(!state.show_google_client_secret)
                        .desired_width(input_w)
                        .hint_text("Desktop OAuth Client Secret"),
                );
                let toggle_label = if state.show_google_client_secret {
                    "Hide"
                } else {
                    "Show"
                };
                if ui
                    .add_sized(vec2(toggle_w, 26.0), egui::Button::new(toggle_label))
                    .clicked()
                {
                    state.show_google_client_secret = !state.show_google_client_secret;
                }
            });

            ui.add_space(10.0);

            let row_w = ui.available_width();
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_max_width((row_w - 58.0).max(160.0));
                    ui.label(
                        RichText::new("Auto-Sync on Changes")
                            .size(12.5)
                            .strong()
                            .color(theme::TEXT_PRIMARY),
                    );
                    ui.label(
                        RichText::new("Automatically sync on startup and after library updates")
                            .size(11.0)
                            .color(theme::TEXT_MUTED),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    draw_toggle_switch(ui, &mut state.google_drive_auto_sync);
                });
            });

            ui.add_space(10.0);

            ui.horizontal_wrapped(|ui| {
                if state.drive_connected {
                    if state.drive_syncing {
                        ui.spinner();
                        ui.add_enabled(false, egui::Button::new("Syncing..."));
                    } else {
                        let sync_btn = egui::Button::new(
                            RichText::new("Sync Now").strong().color(theme::PRIMARY_TEXT),
                        )
                        .fill(theme::PRIMARY)
                        .min_size(vec2(104.0, 28.0));
                        if ui.add(sync_btn).clicked() {
                            *action = Some(SettingsModalAction::SyncGoogleDriveNow);
                        }
                    }

                    let disconnect_btn = egui::Button::new(
                        RichText::new("Disconnect")
                            .size(12.5)
                            .color(theme::TEXT_DANGER),
                    )
                    .fill(Color32::from_rgb(0x29, 0x16, 0x1B))
                    .stroke(Stroke::new(1.0, Color32::from_rgb(0x7F, 0x1D, 0x1D)))
                    .min_size(vec2(96.0, 28.0));
                    if ui
                        .add_enabled(!state.drive_syncing, disconnect_btn)
                        .clicked()
                    {
                        *action = Some(SettingsModalAction::DisconnectGoogleDrive);
                    }
                } else if state.drive_connecting {
                    ui.spinner();
                    ui.add_enabled(
                        false,
                        egui::Button::new("Waiting for Google Login..."),
                    );
                } else {
                    let connect_btn = egui::Button::new(
                        RichText::new("Connect Google Drive")
                            .strong()
                            .color(theme::PRIMARY_TEXT),
                    )
                    .fill(theme::PRIMARY)
                    .min_size(vec2(168.0, 28.0));
                    if ui.add(connect_btn).clicked() {
                        *action = Some(SettingsModalAction::ConnectGoogleDrive {
                            google_client_id: state.google_client_id_input.clone(),
                            google_client_secret: state.google_client_secret_input.clone(),
                            google_drive_auto_sync: state.google_drive_auto_sync,
                        });
                    }
                }
            });

            if let Some(ref err) = state.drive_error {
                ui.add_space(8.0);
                ui.add(
                    egui::Label::new(RichText::new(err).size(11.5).color(theme::TEXT_DANGER))
                        .wrap(),
                );
            }
        });
}

fn render_updates_card(
    ui: &mut egui::Ui,
    update_status: &UpdateStatus,
    last_update_check: Option<&str>,
    is_portable: bool,
    action: &mut Option<SettingsModalAction>,
) {
    egui::Frame::new()
        .fill(theme::BG_CARD)
        .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Application Updates")
                        .size(14.0)
                        .strong()
                        .color(theme::TEXT_PRIMARY),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (bg, fg, mode_lbl) = if is_portable {
                        (
                            Color32::from_rgb(0x1E, 0x3A, 0x8A),
                            theme::BADGE_MOVIE_FG,
                            "PORTABLE",
                        )
                    } else {
                        (
                            Color32::from_rgb(0x13, 0x4E, 0x4A),
                            theme::TEXT_SUCCESS,
                            "INSTALLED",
                        )
                    };
                    theme::draw_badge(ui, mode_lbl, bg, fg);
                });
            });

            ui.add_space(4.0);
            let version_line = match last_update_check {
                Some(ts) => format!("CineVault v{} · Last checked at {ts}", current_version()),
                None => format!("CineVault v{}", current_version()),
            };
            ui.label(
                RichText::new(version_line)
                    .size(12.0)
                    .color(theme::TEXT_MUTED),
            );
            ui.add_space(8.0);

            match update_status {
                UpdateStatus::Idle => {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Check GitHub Releases for newer versions.")
                                .size(12.5)
                                .color(theme::TEXT_MUTED),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button("Check for Updates").clicked() {
                                *action = Some(SettingsModalAction::CheckForUpdates);
                            }
                        });
                    });
                }
                UpdateStatus::Checking => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(
                            RichText::new("Checking GitHub Releases...")
                                .size(12.5)
                                .color(theme::TEXT_MUTED),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add_enabled(false, egui::Button::new("Checking GitHub Releases..."));
                        });
                    });
                }
                UpdateStatus::UpToDate => {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Up to date")
                                .size(12.5)
                                .strong()
                                .color(theme::TEXT_SUCCESS),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button("Check for Updates").clicked() {
                                *action = Some(SettingsModalAction::CheckForUpdates);
                            }
                        });
                    });
                }
                UpdateStatus::Error(err) => {
                    ui.add(
                        egui::Label::new(
                            RichText::new(err).size(12.0).color(theme::TEXT_DANGER),
                        )
                        .wrap(),
                    );
                    ui.add_space(6.0);
                    if ui.button("Check for Updates").clicked() {
                        *action = Some(SettingsModalAction::CheckForUpdates);
                    }
                }
                UpdateStatus::Available(info) => {
                    ui.label(
                        RichText::new(format!(
                            "Update v{} available — {}",
                            info.version, info.release_name
                        ))
                        .size(13.0)
                        .strong()
                        .color(theme::TEXT_SUCCESS),
                    );
                    if !info.release_notes.trim().is_empty() {
                        ui.add_space(6.0);
                        egui::Frame::new()
                            .fill(theme::BG_INPUT)
                            .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::same(8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                egui::ScrollArea::vertical()
                                    .id_salt("update_release_notes_scroll")
                                    .max_height(96.0)
                                    .show(ui, |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(info.release_notes.trim())
                                                    .size(11.5)
                                                    .color(theme::TEXT_MUTED),
                                            )
                                            .wrap(),
                                        );
                                    });
                            });
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if !info.asset_download_url.is_empty() {
                            let dl_label = if info.asset_size_bytes > 0 {
                                let size_mb = info.asset_size_bytes as f64 / (1024.0 * 1024.0);
                                format!("Download Update ({size_mb:.1} MB)")
                            } else {
                                "Download Update".to_string()
                            };
                            let dl_btn = egui::Button::new(
                                RichText::new(dl_label).strong().color(theme::PRIMARY_TEXT),
                            )
                            .fill(theme::PRIMARY)
                            .min_size(vec2(160.0, 30.0));
                            if ui.add(dl_btn).clicked() {
                                *action = Some(SettingsModalAction::DownloadUpdate(info.clone()));
                            }
                        }
                        if !info.html_url.is_empty() && ui.button("Open Release Page").clicked() {
                            let _ = open::that(&info.html_url);
                        }
                    });
                }
                UpdateStatus::Downloading {
                    info,
                    downloaded_bytes,
                    total_bytes,
                } => {
                    let asset_lbl = if info.asset_name.is_empty() {
                        "update"
                    } else {
                        info.asset_name.as_str()
                    };
                    ui.label(
                        RichText::new(format!("Downloading {asset_lbl}..."))
                            .size(12.5)
                            .color(theme::TEXT_PRIMARY),
                    );
                    ui.add_space(6.0);
                    let dl_mb = *downloaded_bytes as f64 / (1024.0 * 1024.0);
                    let (progress, bar_text) = if *total_bytes > 0 {
                        let frac = (*downloaded_bytes as f32 / *total_bytes as f32).clamp(0.0, 1.0);
                        let total_mb = *total_bytes as f64 / (1024.0 * 1024.0);
                        (
                            frac,
                            format!("{dl_mb:.1} / {total_mb:.1} MB ({:.0}%)", frac * 100.0),
                        )
                    } else {
                        (0.0, format!("{dl_mb:.1} MB downloaded..."))
                    };
                    ui.add(
                        egui::ProgressBar::new(progress)
                            .text(bar_text)
                            .desired_width(ui.available_width()),
                    );
                }
                UpdateStatus::ReadyToInstall { info, .. } => {
                    ui.label(
                        RichText::new(format!(
                            "CineVault v{} downloaded and ready to install.",
                            info.version
                        ))
                        .size(12.5)
                        .strong()
                        .color(theme::TEXT_SUCCESS),
                    );
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let install_btn = egui::Button::new(
                            RichText::new("Install & Restart")
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(Color32::from_rgb(0x05, 0x96, 0x69))
                        .stroke(Stroke::new(1.0, theme::TEXT_SUCCESS))
                        .min_size(vec2(148.0, 32.0));
                        if ui.add(install_btn).clicked() {
                            *action = Some(SettingsModalAction::InstallUpdate);
                        }
                        if !info.html_url.is_empty() && ui.button("Open Release Page").clicked() {
                            let _ = open::that(&info.html_url);
                        }
                    });
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{RawInput, Rect, Shape};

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

    #[test]
    fn developer_options_toggle_gates_imdb_and_tmdb_cards() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let dir = std::env::temp_dir().join(format!(
            "cinevault_settings_ui_test_{}",
            std::process::id()
        ));
        let cfg = AppConfig::load_from_dir(dir);
        assert!(!cfg.developer_mode);

        let mut state = SettingsModalState::new(&cfg, 0, 0);
        assert!(!state.developer_mode);

        // 1. Default OFF: Developer Options visible, IMDb & TMDB cards hidden
        let mut off_texts = Vec::new();
        for _ in 0..2 {
            let mut off_out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 1800.0))),
                    ..Default::default()
                },
                |_| {
                    render_settings_modal(
                        &ctx,
                        &mut state,
                        &cfg,
                        &UpdateStatus::Idle,
                        None,
                        true,
                    );
                },
            );
            off_texts = collect_texts(&off_out.shapes);
            off_out.textures_delta.clear();
        }

        assert!(
            off_texts.iter().any(|t| t == "Developer Options"),
            "expected 'Developer Options' in {off_texts:?}"
        );
        assert!(off_texts.iter().any(|t| t == "Export JSON"));
        assert!(off_texts.iter().any(|t| t == "Import JSON"));
        assert!(off_texts
            .iter()
            .any(|t| t == "Streaming Region (Where to Watch)"));
        assert!(!off_texts.iter().any(|t| t == "IMDb (Primary Database)"));
        assert!(!off_texts.iter().any(|t| t == "Optional OMDb API Key"));
        assert!(!off_texts
            .iter()
            .any(|t| t == "TMDB (Fallback & Media Assets Only)"));
        assert!(!off_texts.iter().any(|t| t == "TMDB API Key (Optional)"));

        // 2. Toggle ON: both API cards render cleanly
        state.developer_mode = true;
        let mut on_texts = Vec::new();
        for _ in 0..2 {
            let mut on_out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 1800.0))),
                    ..Default::default()
                },
                |_| {
                    render_settings_modal(
                        &ctx,
                        &mut state,
                        &cfg,
                        &UpdateStatus::Idle,
                        None,
                        true,
                    );
                },
            );
            on_texts = collect_texts(&on_out.shapes);
            on_out.textures_delta.clear();
        }

        assert!(on_texts.iter().any(|t| t == "Developer Options"));
        assert!(on_texts.iter().any(|t| t == "IMDb (Primary Database)"));
        assert!(on_texts.iter().any(|t| t == "Optional OMDb API Key"));
        assert!(on_texts
            .iter()
            .any(|t| t == "TMDB (Fallback & Media Assets Only)"));
        assert!(on_texts.iter().any(|t| t == "TMDB API Key (Optional)"));
        assert!(on_texts
            .iter()
            .any(|t| t == "Streaming Region (Where to Watch)"));
    }

    #[test]
    fn google_drive_sync_card_renders_disconnected_and_connected_states() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let dir = std::env::temp_dir().join(format!(
            "cinevault_settings_gd_ui_test_{}",
            std::process::id()
        ));
        let cfg = AppConfig::load_from_dir(dir.clone());
        let mut state = SettingsModalState::new(&cfg, 0, 0);

        let mut disconnected_texts = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 1800.0))),
                    ..Default::default()
                },
                |_| {
                    render_settings_modal(
                        &ctx,
                        &mut state,
                        &cfg,
                        &UpdateStatus::Idle,
                        None,
                        true,
                    );
                },
            );
            disconnected_texts = collect_texts(&out.shapes);
            out.textures_delta.clear();
        }

        assert!(disconnected_texts
            .iter()
            .any(|t| t == "Google Drive Cross-Device Sync"));
        assert!(disconnected_texts.iter().any(|t| t == "Not Connected"));
        assert!(disconnected_texts
            .iter()
            .any(|t| t == "Google OAuth Client ID"));
        assert!(disconnected_texts
            .iter()
            .any(|t| t == "Google OAuth Client Secret"));
        assert!(disconnected_texts
            .iter()
            .any(|t| t == "Auto-Sync on Changes"));
        assert!(disconnected_texts
            .iter()
            .any(|t| t == "Connect Google Drive"));

        state.drive_connected = true;
        state.drive_account_email = Some("viewer@gmail.com".to_string());
        state.drive_last_synced = Some("14:20".to_string());
        let mut connected_texts = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 1800.0))),
                    ..Default::default()
                },
                |_| {
                    render_settings_modal(
                        &ctx,
                        &mut state,
                        &cfg,
                        &UpdateStatus::Idle,
                        None,
                        true,
                    );
                },
            );
            connected_texts = collect_texts(&out.shapes);
            out.textures_delta.clear();
        }

        assert!(connected_texts.iter().any(|t| t == "Connected"));
        assert!(connected_texts.iter().any(|t| t == "Sync Now"));
        assert!(connected_texts.iter().any(|t| t == "Disconnect"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_modal_renders_on_foreground_with_crisp_sections() {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);
        let dir = std::env::temp_dir().join(format!(
            "cinevault_settings_fg_test_{}",
            std::process::id()
        ));
        let cfg = AppConfig::load_from_dir(dir.clone());
        let mut state = SettingsModalState::new(&cfg, 0, 0);

        let mut texts = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 1800.0))),
                    ..Default::default()
                },
                |_| {
                    render_settings_modal(
                        &ctx,
                        &mut state,
                        &cfg,
                        &UpdateStatus::Idle,
                        None,
                        false,
                    );
                },
            );
            texts = collect_texts(&out.shapes);
            out.textures_delta.clear();
        }

        let middle_layer = ctx.memory(|m| m.areas().top_layer_id(Order::Middle));
        let foreground_layer = ctx.memory(|m| m.areas().top_layer_id(Order::Foreground));
        assert!(
            middle_layer.is_some(),
            "expected backdrop dimmer to be rendered on Order::Middle"
        );
        assert!(
            foreground_layer.is_some(),
            "expected settings_modal_window to be rendered on Order::Foreground"
        );

        for heading in [
            "Settings",
            "Application Updates",
            "Library Backup & Region",
            "Google Drive Cross-Device Sync",
            "Developer Options",
        ] {
            assert!(
                texts.iter().any(|t| t == heading),
                "expected section heading '{heading}' in {texts:?}"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
