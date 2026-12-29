use crate::config::{AppConfig, REGIONS};
use crate::ui::{boot_splash, theme};
use crate::updater::{current_version, ReleaseInfo, UpdateStatus};
use egui::{
    vec2, Align, Align2, Color32, CornerRadius, CursorIcon, Key, Layout, Margin, Order, Pos2,
    Rect, RichText, Sense, Stroke, StrokeKind,
};
use std::f32::consts::TAU;

const MODAL_BG: Color32 = Color32::from_rgb(0x0D, 0x11, 0x1A);
const SIDEBAR_BG: Color32 = Color32::from_rgb(0x0A, 0x0E, 0x15);
const CARD_BG: Color32 = Color32::from_rgb(0x14, 0x1A, 0x24);
const MODAL_BORDER: Color32 = Color32::from_rgb(0x23, 0x2C, 0x3B);
const CARD_BORDER: Color32 = Color32::from_rgb(0x23, 0x2C, 0x3C);
const SAGE_GREEN: Color32 = Color32::from_rgb(0x86, 0xEF, 0xAC);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    General,
    Library,
    CloudSync,
    Developer,
    Storage,
    Interface,
    About,
}

impl SettingsTab {
    const ALL: [SettingsTab; 7] = [
        SettingsTab::General,
        SettingsTab::Library,
        SettingsTab::CloudSync,
        SettingsTab::Developer,
        SettingsTab::Storage,
        SettingsTab::Interface,
        SettingsTab::About,
    ];

    fn label(self) -> &'static str {
        match self {
            SettingsTab::General => "General & Updates",
            SettingsTab::Library => "Library & Backup",
            SettingsTab::CloudSync => "Cloud Sync",
            SettingsTab::Developer => "Developer Options",
            SettingsTab::Storage => "Storage & Cache",
            SettingsTab::Interface => "Interface & Display",
            SettingsTab::About => "About",
        }
    }

    fn header_title(self) -> &'static str {
        match self {
            SettingsTab::General => "Settings — General & Account Sync",
            SettingsTab::Library => "Settings — Library & Backup",
            SettingsTab::CloudSync => "Settings — Cloud Sync",
            SettingsTab::Developer => "Settings — Developer Options",
            SettingsTab::Storage => "Settings — Storage & Cache",
            SettingsTab::Interface => "Settings — Interface & Display",
            SettingsTab::About => "Settings — About CineVault",
        }
    }

    fn header_subtitle(self) -> &'static str {
        match self {
            SettingsTab::General => {
                "Manage your movie archive, cloud backups, regional streaming, and developer API keys."
            }
            SettingsTab::Library => {
                "Export or restore your personal JSON backup and set your streaming provider region."
            }
            SettingsTab::CloudSync => {
                "Configure Google Drive OAuth credentials and automatic cross-device watchlist syncing."
            }
            SettingsTab::Developer => {
                "Manage optional OMDb and TMDB API keys and inspect metadata database status."
            }
            SettingsTab::Storage => {
                "Inspect local configuration and SQLite paths or reclaim disk image cache space."
            }
            SettingsTab::Interface => {
                "Review CineVault's Noir Gold visual system, window chrome, and startup presentation."
            }
            SettingsTab::About => {
                "Version details, runtime mode, and local-first cinema archive architecture."
            }
        }
    }
}

pub struct SettingsModalState {
    pub active_tab: SettingsTab,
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
            active_tab: SettingsTab::General,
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

    let modal_w = (screen.width() - 48.0).clamp(620.0, 860.0);
    let modal_h = (screen.height() - 64.0).clamp(420.0, 560.0);
    let sidebar_w = 224.0_f32;

    egui::Window::new("settings_modal_window")
        .order(Order::Foreground)
        .interactable(true)
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .fixed_size(vec2(modal_w, modal_h))
        .frame(
            egui::Frame::new()
                .fill(MODAL_BG)
                .stroke(Stroke::new(1.0, MODAL_BORDER))
                .corner_radius(CornerRadius::same(14))
                .inner_margin(Margin::ZERO),
        )
        .show(ctx, |ui| {
            let (modal_rect, _) = ui.allocate_exact_size(vec2(modal_w, modal_h), Sense::hover());

            let sidebar_rect = Rect::from_min_max(
                modal_rect.min,
                Pos2::new(modal_rect.left() + sidebar_w, modal_rect.bottom()),
            );
            ui.painter().rect_filled(
                sidebar_rect,
                CornerRadius {
                    nw: 14,
                    ne: 0,
                    sw: 14,
                    se: 0,
                },
                SIDEBAR_BG,
            );
            ui.painter().line_segment(
                [
                    Pos2::new(sidebar_rect.right(), modal_rect.top()),
                    Pos2::new(sidebar_rect.right(), modal_rect.bottom()),
                ],
                Stroke::new(1.0, MODAL_BORDER),
            );

            let content_rect = Rect::from_min_max(
                Pos2::new(sidebar_rect.right() + 1.0, modal_rect.top()),
                modal_rect.max,
            );

            // LEFT SIDEBAR (explicit top-down column)
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(sidebar_rect.shrink2(vec2(14.0, 18.0)))
                    .layout(egui::Layout::top_down(egui::Align::Min)),
                |ui| {
                    render_sidebar(ctx, ui, state);
                },
            );

            // RIGHT MAIN CONTENT AREA
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(content_rect.shrink2(vec2(20.0, 18.0)))
                    .layout(egui::Layout::top_down(egui::Align::Min)),
                |ui| {
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                    let inner_w = ui.available_width();

                    render_right_header(ui, state.active_tab, &mut action);
                    ui.add_space(10.0);

                    let (hsep, _) = ui.allocate_exact_size(vec2(inner_w, 1.0), Sense::hover());
                    ui.painter().line_segment(
                        [
                            Pos2::new(hsep.left(), hsep.center().y),
                            Pos2::new(hsep.right(), hsep.center().y),
                        ],
                        Stroke::new(1.0, MODAL_BORDER),
                    );
                    ui.add_space(12.0);

                    let footer_h = 44.0_f32;
                    let scroll_h = (ui.available_height() - footer_h - 10.0).max(160.0);
                    egui::ScrollArea::vertical()
                        .id_salt(("settings_modal_scroll", state.active_tab as u8))
                        .max_height(scroll_h)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.set_width((inner_w - 10.0).max(300.0));
                            render_tab_content(
                                ctx,
                                ui,
                                state,
                                config,
                                update_status,
                                last_update_check,
                                is_portable,
                                &mut action,
                            );
                        });

                    let rem = ui.available_height() - footer_h;
                    if rem > 0.0 {
                        ui.add_space(rem);
                    }

                    let (fsep, _) = ui.allocate_exact_size(vec2(inner_w, 1.0), Sense::hover());
                    ui.painter().line_segment(
                        [
                            Pos2::new(fsep.left(), fsep.center().y),
                            Pos2::new(fsep.right(), fsep.center().y),
                        ],
                        Stroke::new(1.0, MODAL_BORDER),
                    );
                    ui.add_space(10.0);
                    render_footer_bar(ui, state, &mut action);
                },
            );
        });

    action
}

fn render_sidebar(ctx: &egui::Context, ui: &mut egui::Ui, state: &mut SettingsModalState) {
    ui.spacing_mut().item_spacing = vec2(0.0, 6.0);
    let col_w = ui.available_width();

    // 1. Top Branding Lockup (height: 44.0 px)
    let (brand_rect, _) = ui.allocate_exact_size(vec2(col_w, 44.0), Sense::hover());
    let logo_rect = Rect::from_center_size(
        Pos2::new(brand_rect.left() + 18.0, brand_rect.center().y),
        vec2(26.0, 26.0),
    );
    if let Some(tex) = boot_splash::cinevault_logo_texture(ctx) {
        ui.painter().image(
            tex.id(),
            logo_rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        boot_splash::paint_fallback_logo_emblem(ui.painter(), logo_rect.center(), 13.0, 1.0);
    }
    ui.painter().text(
        Pos2::new(brand_rect.left() + 40.0, brand_rect.top() + 5.0),
        Align2::LEFT_TOP,
        "CineVault",
        egui::FontId::new(16.0, egui::FontFamily::Proportional),
        Color32::from_rgb(0xF8, 0xFA, 0xFC),
    );
    ui.painter().text(
        Pos2::new(brand_rect.left() + 40.0, brand_rect.top() + 24.0),
        Align2::LEFT_TOP,
        "SETTINGS",
        egui::FontId::new(10.0, egui::FontFamily::Proportional),
        theme::PRIMARY,
    );

    ui.add_space(16.0);

    // 2. 7 Vertically Stacked Sidebar Navigation Rows
    for tab in SettingsTab::ALL {
        let is_active = state.active_tab == tab;
        let (row_rect, row_resp) = ui.allocate_exact_size(vec2(col_w, 36.0), Sense::click());
        let row_resp = row_resp.on_hover_cursor(CursorIcon::PointingHand);
        let hovered = row_resp.hovered();

        if is_active {
            ui.painter().rect(
                row_rect,
                CornerRadius::same(8),
                Color32::from_rgba_unmultiplied(232, 176, 75, 40),
                Stroke::new(1.0, Color32::from_rgba_unmultiplied(232, 176, 75, 110)),
                StrokeKind::Inside,
            );
        } else if hovered {
            ui.painter().rect_filled(
                row_rect,
                CornerRadius::same(8),
                Color32::from_rgba_unmultiplied(255, 255, 255, 12),
            );
        }

        let icon_center = Pos2::new(row_rect.left() + 18.0, row_rect.center().y);
        let icon_color = if is_active {
            theme::PRIMARY
        } else {
            Color32::from_rgb(0x94, 0xA3, 0xB8)
        };
        paint_sidebar_icon(ui.painter(), tab, icon_center, icon_color);

        // Compute right badge first so label truncates cleanly before it
        let badge_w = match tab {
            SettingsTab::General => {
                let ver_text = format!("v{}", current_version());
                paint_sidebar_pill(
                    ui.painter(),
                    row_rect,
                    &ver_text,
                    Color32::from_rgb(0x13, 0x4E, 0x4A),
                    SAGE_GREEN,
                    true,
                )
            }
            SettingsTab::CloudSync => {
                if state.drive_connected {
                    paint_sidebar_pill(
                        ui.painter(),
                        row_rect,
                        "Connected",
                        Color32::from_rgb(0x13, 0x4E, 0x4A),
                        SAGE_GREEN,
                        true,
                    )
                } else {
                    paint_sidebar_pill(
                        ui.painter(),
                        row_rect,
                        "Offline",
                        Color32::from_rgb(0x1E, 0x26, 0x34),
                        theme::TEXT_MUTED,
                        false,
                    )
                }
            }
            SettingsTab::Developer => {
                let (lbl, bg, fg) = if state.developer_mode {
                    ("On", Color32::from_rgba_unmultiplied(232, 176, 75, 42), theme::PRIMARY)
                } else {
                    ("Off", Color32::from_rgb(0x1E, 0x26, 0x34), theme::TEXT_MUTED)
                };
                paint_sidebar_pill(ui.painter(), row_rect, lbl, bg, fg, false)
            }
            _ => 0.0,
        };

        let text_color = if is_active {
            Color32::WHITE
        } else if hovered {
            Color32::from_rgb(0xF8, 0xFA, 0xFC)
        } else {
            Color32::from_rgb(0xCB, 0xD5, 0xE1)
        };
        let label_x = row_rect.left() + 34.0;
        let max_label_w = (row_rect.right() - label_x - badge_w - 8.0).max(40.0);
        let mut job = egui::text::LayoutJob::single_section(
            tab.label().to_string(),
            egui::TextFormat {
                font_id: egui::FontId::new(12.5, egui::FontFamily::Proportional),
                color: text_color,
                ..Default::default()
            },
        );
        job.wrap.max_width = max_label_w;
        job.wrap.max_rows = 1;
        let galley = ui.painter().layout_job(job);
        ui.painter().galley(
            Pos2::new(label_x, row_rect.center().y - galley.size().y * 0.5),
            galley,
            text_color,
        );

        if row_resp.clicked() {
            state.active_tab = tab;
        }
    }
}

fn paint_sidebar_pill(
    painter: &egui::Painter,
    row_rect: Rect,
    text: &str,
    bg: Color32,
    fg: Color32,
    with_dot: bool,
) -> f32 {
    let font = egui::FontId::new(9.5, egui::FontFamily::Proportional);
    let galley = painter.layout_no_wrap(text.to_string(), font, fg);
    let dot_w = if with_dot { 8.0 } else { 0.0 };
    let pill_w = galley.size().x + dot_w + 10.0;
    let pill_h = 16.0;
    let pill_rect = Rect::from_min_size(
        Pos2::new(
            row_rect.right() - pill_w - 8.0,
            row_rect.center().y - pill_h * 0.5,
        ),
        vec2(pill_w, pill_h),
    );
    painter.rect_filled(pill_rect, CornerRadius::same(8), bg);
    if with_dot {
        painter.circle_filled(
            Pos2::new(pill_rect.left() + 6.5, pill_rect.center().y),
            2.2,
            fg,
        );
    }
    painter.galley(
        Pos2::new(
            pill_rect.left() + 5.0 + dot_w,
            pill_rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        fg,
    );
    pill_w + 8.0
}

fn paint_sidebar_icon(painter: &egui::Painter, tab: SettingsTab, c: Pos2, color: Color32) {
    let st = Stroke::new(1.3, color);
    match tab {
        SettingsTab::General => {
            painter.circle_stroke(c, 3.2, st);
            for i in 0..6 {
                let a = (i as f32 / 6.0) * TAU;
                let dir = vec2(a.cos(), a.sin());
                painter.line_segment([c + dir * 4.4, c + dir * 6.0], st);
            }
        }
        SettingsTab::Library => {
            let r = Rect::from_center_size(c, vec2(11.0, 9.5));
            painter.rect_stroke(r, CornerRadius::same(2), st, StrokeKind::Inside);
            painter.line_segment(
                [Pos2::new(r.left(), r.top() + 3.0), Pos2::new(r.right(), r.top() + 3.0)],
                st,
            );
            painter.line_segment(
                [Pos2::new(c.x - 2.0, c.y + 1.5), Pos2::new(c.x + 2.0, c.y + 1.5)],
                st,
            );
        }
        SettingsTab::CloudSync => {
            painter.circle_stroke(c + vec2(-2.2, 0.4), 3.0, st);
            painter.circle_stroke(c + vec2(1.4, -0.8), 3.6, st);
            painter.line_segment(
                [c + vec2(-4.5, 3.4), c + vec2(4.6, 3.4)],
                st,
            );
        }
        SettingsTab::Developer => {
            painter.line_segment([c + vec2(-2.5, -3.5), c + vec2(-5.5, 0.0)], st);
            painter.line_segment([c + vec2(-5.5, 0.0), c + vec2(-2.5, 3.5)], st);
            painter.line_segment([c + vec2(2.5, -3.5), c + vec2(5.5, 0.0)], st);
            painter.line_segment([c + vec2(5.5, 0.0), c + vec2(2.5, 3.5)], st);
            painter.line_segment([c + vec2(1.0, -4.0), c + vec2(-1.0, 4.0)], st);
        }
        SettingsTab::Storage => {
            let r1 = Rect::from_center_size(c + vec2(0.0, -3.0), vec2(11.0, 4.5));
            let r2 = Rect::from_center_size(c + vec2(0.0, 3.0), vec2(11.0, 4.5));
            painter.rect_stroke(r1, CornerRadius::same(2), st, StrokeKind::Inside);
            painter.rect_stroke(r2, CornerRadius::same(2), st, StrokeKind::Inside);
            painter.circle_filled(Pos2::new(r1.right() - 2.5, r1.center().y), 1.0, color);
            painter.circle_filled(Pos2::new(r2.right() - 2.5, r2.center().y), 1.0, color);
        }
        SettingsTab::Interface => {
            painter.circle_stroke(c, 5.5, st);
            painter.circle_filled(c + vec2(-1.8, -1.6), 1.1, color);
            painter.circle_filled(c + vec2(1.8, -1.2), 1.1, color);
            painter.circle_filled(c + vec2(0.0, 2.0), 1.2, theme::PRIMARY);
        }
        SettingsTab::About => {
            painter.circle_stroke(c, 5.5, st);
            painter.circle_filled(c + vec2(0.0, -2.4), 1.0, color);
            painter.line_segment([c + vec2(0.0, -0.4), c + vec2(0.0, 3.2)], st);
        }
    }
}

fn render_right_header(
    ui: &mut egui::Ui,
    active_tab: SettingsTab,
    action: &mut Option<SettingsModalAction>,
) {
    let row_w = ui.available_width();
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_max_width((row_w - 36.0).max(200.0));
            ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
            ui.label(
                RichText::new(active_tab.header_title())
                    .size(17.0)
                    .strong()
                    .color(theme::TEXT_PRIMARY),
            );
            ui.add(
                egui::Label::new(
                    RichText::new(active_tab.header_subtitle())
                        .size(11.5)
                        .color(theme::TEXT_MUTED),
                )
                .wrap(),
            );
        });

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let (close_rect, close_resp) =
                ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
            let close_resp = close_resp.on_hover_cursor(CursorIcon::PointingHand);
            let hovered = close_resp.hovered();
            ui.painter().rect(
                close_rect,
                CornerRadius::same(12),
                if hovered {
                    Color32::from_rgb(0x23, 0x2C, 0x3C)
                } else {
                    Color32::from_rgb(0x16, 0x1D, 0x2A)
                },
                Stroke::new(
                    1.0,
                    if hovered {
                        theme::PRIMARY
                    } else {
                        CARD_BORDER
                    },
                ),
                StrokeKind::Inside,
            );
            let cc = close_rect.center();
            let x_col = if hovered {
                Color32::WHITE
            } else {
                theme::TEXT_NAV_INACTIVE
            };
            ui.painter().line_segment(
                [cc + vec2(-3.6, -3.6), cc + vec2(3.6, 3.6)],
                Stroke::new(1.4, x_col),
            );
            ui.painter().line_segment(
                [cc + vec2(3.6, -3.6), cc + vec2(-3.6, 3.6)],
                Stroke::new(1.4, x_col),
            );
            if close_resp.clicked() {
                *action = Some(SettingsModalAction::Close);
            }
        });
    });
}

fn render_footer_bar(
    ui: &mut egui::Ui,
    state: &SettingsModalState,
    action: &mut Option<SettingsModalAction>,
) {
    ui.horizontal(|ui| {
        if let Some(ref err) = state.error_message {
            ui.add(
                egui::Label::new(RichText::new(err).size(11.5).color(theme::TEXT_DANGER)).wrap(),
            );
        } else {
            ui.label(
                RichText::new("✓ All configuration changes saved locally to .env")
                    .size(11.5)
                    .color(SAGE_GREEN),
            );
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
            let save_btn = egui::Button::new(
                RichText::new("Save Settings")
                    .size(12.5)
                    .strong()
                    .color(MODAL_BG),
            )
            .fill(theme::PRIMARY)
            .corner_radius(CornerRadius::same(8))
            .min_size(vec2(118.0, 32.0));
            if ui
                .add(save_btn)
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                *action = Some(SettingsModalAction::Save {
                    tmdb_api_key: state.api_key_input.clone(),
                    omdb_api_key: state.omdb_key_input.clone(),
                    region: state.selected_region.clone(),
                    developer_mode: state.developer_mode,
                    google_client_id: state.google_client_id_input.clone(),
                    google_client_secret: state.google_client_secret_input.clone(),
                    google_drive_auto_sync: state.google_drive_auto_sync,
                });
            }

            let cancel_btn = egui::Button::new(
                RichText::new("Cancel")
                    .size(12.5)
                    .color(theme::TEXT_NAV_INACTIVE),
            )
            .fill(Color32::from_rgb(0x18, 0x20, 0x2D))
            .stroke(Stroke::new(1.0, MODAL_BORDER))
            .corner_radius(CornerRadius::same(8))
            .min_size(vec2(84.0, 32.0));
            if ui
                .add(cancel_btn)
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                *action = Some(SettingsModalAction::Close);
            }
        });
    });
}

#[allow(clippy::too_many_arguments)]
fn render_tab_content(
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    state: &mut SettingsModalState,
    config: &AppConfig,
    update_status: &UpdateStatus,
    last_update_check: Option<&str>,
    is_portable: bool,
    action: &mut Option<SettingsModalAction>,
) {
    match state.active_tab {
        SettingsTab::General => {
            render_updates_card(ui, update_status, last_update_check, is_portable, action);
            ui.add_space(12.0);
            render_backup_region_card(ui, state, action);
            ui.add_space(12.0);
            render_google_drive_card(ui, state, action);
            ui.add_space(12.0);
            render_developer_cards(ui, state);
            ui.add_space(12.0);
            render_storage_card(ui, state, config, action);
        }
        SettingsTab::Library => {
            render_backup_region_card(ui, state, action);
        }
        SettingsTab::CloudSync => {
            render_google_drive_card(ui, state, action);
        }
        SettingsTab::Developer => {
            render_developer_cards(ui, state);
        }
        SettingsTab::Storage => {
            render_storage_card(ui, state, config, action);
        }
        SettingsTab::Interface => {
            render_interface_card(ui);
        }
        SettingsTab::About => {
            render_about_card(ctx, ui, is_portable);
        }
    }
}

fn card_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(CARD_BG)
        .stroke(Stroke::new(1.0, CARD_BORDER))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(14))
}

fn frosted_outline_button(label: &str, min_size: egui::Vec2) -> egui::Button<'static> {
    egui::Button::new(
        RichText::new(label)
            .size(12.0)
            .color(theme::TEXT_PRIMARY),
    )
    .fill(Color32::from_rgb(0x1A, 0x22, 0x30))
    .stroke(Stroke::new(1.0, Color32::from_rgb(0x2D, 0x37, 0x4B)))
    .corner_radius(CornerRadius::same(7))
    .min_size(min_size)
}

fn render_backup_region_card(
    ui: &mut egui::Ui,
    state: &mut SettingsModalState,
    action: &mut Option<SettingsModalAction>,
) {
    card_frame().show(ui, |ui| {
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
        ui.add_space(10.0);

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            if ui
                .add(frosted_outline_button("↑ Export JSON", vec2(114.0, 28.0)))
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                *action = Some(SettingsModalAction::ExportJson);
            }
            if ui
                .add(frosted_outline_button("↓ Import JSON", vec2(114.0, 28.0)))
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                *action = Some(SettingsModalAction::ImportJson);
            }
        });

        ui.add_space(12.0);

        ui.label(
            RichText::new("Streaming Region (Where to Watch)")
                .size(12.5)
                .strong()
                .color(theme::TEXT_PRIMARY),
        );
        ui.add_space(5.0);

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
                    ui.selectable_value(&mut state.selected_region, (*code).to_string(), label);
                }
            });
    });
}

fn render_developer_cards(ui: &mut egui::Ui, state: &mut SettingsModalState) {
    card_frame().show(ui, |ui| {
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
                            "Show IMDb / OMDb / TMDB API key inputs and streaming overrides",
                        )
                        .size(11.5)
                        .color(theme::TEXT_MUTED),
                    )
                    .wrap(),
                );
            });

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                draw_toggle_switch(ui, &mut state.developer_mode);
            });
        });

        if state.developer_mode {
            ui.add_space(12.0);

            // Primary Database: IMDb + Optional OMDb
            egui::Frame::new()
                .fill(Color32::from_rgb(0x10, 0x15, 0x1E))
                .stroke(Stroke::new(1.0, CARD_BORDER))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("IMDb (Primary Database)")
                                .size(13.5)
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
                    ui.add_space(3.0);
                    ui.label(
                        RichText::new("Active (No API Key Required)")
                            .size(11.5)
                            .color(theme::TEXT_SUCCESS),
                    );
                    ui.add_space(8.0);
                    render_masked_input_row(
                        ui,
                        "Optional OMDb API Key",
                        &mut state.omdb_key_input,
                        &mut state.show_omdb_key,
                        "Optional OMDb key for full plot, cast & Rotten Tomatoes",
                    );
                });

            ui.add_space(10.0);

            // Secondary Database: TMDB
            egui::Frame::new()
                .fill(Color32::from_rgb(0x10, 0x15, 0x1E))
                .stroke(Stroke::new(1.0, CARD_BORDER))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("TMDB (Fallback & Media Assets Only)")
                                .size(13.5)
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
                    ui.add_space(3.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "Optional API key (v3 or v4 token) for widescreen backdrops, official trailers, regional streaming providers, and cast photos.",
                            )
                            .size(11.5)
                            .color(theme::TEXT_MUTED),
                        )
                        .wrap(),
                    );
                    ui.add_space(8.0);
                    render_masked_input_row(
                        ui,
                        "TMDB API Key (Optional)",
                        &mut state.api_key_input,
                        &mut state.show_api_key,
                        "Enter TMDB v3 key or v4 JWT bearer token",
                    );
                });
        }
    });
}

fn render_masked_input_row(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut String,
    revealed: &mut bool,
    hint: &str,
) {
    ui.label(
        RichText::new(label)
            .size(12.0)
            .strong()
            .color(theme::TEXT_PRIMARY),
    );
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let toggle_w = 58.0;
        let input_w = (ui.available_width() - toggle_w - 8.0).max(110.0);
        ui.add(
            egui::TextEdit::singleline(value)
                .password(!*revealed)
                .desired_width(input_w)
                .hint_text(hint),
        );
        let toggle_label = if *revealed { "Hide" } else { "Show" };
        if ui
            .add(frosted_outline_button(toggle_label, vec2(toggle_w, 26.0)))
            .on_hover_cursor(CursorIcon::PointingHand)
            .clicked()
        {
            *revealed = !*revealed;
        }
    });
}

fn render_storage_card(
    ui: &mut egui::Ui,
    state: &SettingsModalState,
    config: &AppConfig,
    action: &mut Option<SettingsModalAction>,
) {
    card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            RichText::new("Storage & Disk Cache")
                .size(14.0)
                .strong()
                .color(theme::TEXT_PRIMARY),
        );
        ui.add_space(8.0);

        egui::Frame::new()
            .fill(Color32::from_rgb(0x10, 0x15, 0x1E))
            .stroke(Stroke::new(1.0, CARD_BORDER))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(
                    egui::Label::new(
                        RichText::new(format!(".env: {}", config.env_path.display()))
                            .size(11.5)
                            .color(theme::TEXT_MUTED),
                    )
                    .wrap(),
                );
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("Database: {}", config.db_path.display()))
                            .size(11.5)
                            .color(theme::TEXT_MUTED),
                    )
                    .wrap(),
                );
            });

        ui.add_space(10.0);

        ui.horizontal(|ui| {
            let mb = state.cache_bytes as f64 / (1024.0 * 1024.0);
            ui.label(
                RichText::new(format!(
                    "Disk Image Cache: {} cached files · {:.2} MB",
                    state.cache_file_count, mb
                ))
                .size(12.0)
                .color(theme::TEXT_MUTED),
            );

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let clear_btn = egui::Button::new(
                    RichText::new("Clear Image Cache")
                        .size(12.0)
                        .color(theme::TEXT_DANGER),
                )
                .fill(Color32::from_rgb(0x29, 0x16, 0x1B))
                .stroke(Stroke::new(1.0, Color32::from_rgb(0x7F, 0x1D, 0x1D)))
                .corner_radius(CornerRadius::same(7))
                .min_size(vec2(130.0, 28.0));
                if ui
                    .add(clear_btn)
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    *action = Some(SettingsModalAction::ClearImageCache);
                }
            });
        });
    });
}

fn render_interface_card(ui: &mut egui::Ui) {
    card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            RichText::new("Interface & Display")
                .size(14.0)
                .strong()
                .color(theme::TEXT_PRIMARY),
        );
        ui.add_space(4.0);
        ui.add(
            egui::Label::new(
                RichText::new(
                    "CineVault uses the Noir Gold obsidian visual system with liquid-glass navigation chrome and borderless work-area maximize framing.",
                )
                .size(11.5)
                .color(theme::TEXT_MUTED),
            )
            .wrap(),
        );
        ui.add_space(12.0);

        for (title, val) in [
            ("Theme Palette", "Noir Gold (#080A0F Obsidian / #E8B04B Gold)"),
            ("Window Mode", "Frameless Desktop Window (Taskbar-Aware Work Area)"),
            ("Navigation Chrome", "Floating Liquid-Glass Capsule + Inline Details View"),
        ] {
            egui::Frame::new()
                .fill(Color32::from_rgb(0x10, 0x15, 0x1E))
                .stroke(Stroke::new(1.0, CARD_BORDER))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(title).size(12.0).strong().color(theme::TEXT_PRIMARY));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(RichText::new(val).size(11.5).color(theme::TEXT_MUTED));
                        });
                    });
                });
            ui.add_space(6.0);
        }
    });
}

fn render_about_card(ctx: &egui::Context, ui: &mut egui::Ui, is_portable: bool) {
    card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = vec2(12.0, 0.0);
            let (logo_rect, _) = ui.allocate_exact_size(vec2(42.0, 42.0), Sense::hover());
            if let Some(tex) = boot_splash::cinevault_logo_texture(ctx) {
                ui.painter().image(
                    tex.id(),
                    logo_rect,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
            } else {
                boot_splash::paint_fallback_logo_emblem(
                    ui.painter(),
                    logo_rect.center(),
                    21.0,
                    1.0,
                );
            }

            ui.vertical(|ui| {
                ui.label(
                    RichText::new(format!("CineVault v{}", current_version()))
                        .size(16.0)
                        .strong()
                        .color(theme::TEXT_PRIMARY),
                );
                ui.label(
                    RichText::new("Personal Cinema Archive — Local-First Rust Desktop Edition")
                        .size(12.0)
                        .color(theme::PRIMARY),
                );
            });
        });

        ui.add_space(12.0);
        let mode = if is_portable {
            "Portable (.exe + local .env & SQLite DB)"
        } else {
            "Installed (AppData storage)"
        };
        ui.add(
            egui::Label::new(
                RichText::new(format!(
                    "Distribution Mode: {mode}\nPrimary Catalog: IMDb + Wikidata + TVMaze + Jikan\nFallback Assets: TMDB & OMDb (Optional)"
                ))
                .size(11.5)
                .color(theme::TEXT_MUTED),
            )
            .wrap(),
        );
    });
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

fn draw_status_pill_with_dot(ui: &mut egui::Ui, label: &str, bg: Color32, fg: Color32) {
    egui::Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = vec2(5.0, 0.0);
                let (dot_r, _) = ui.allocate_exact_size(vec2(6.0, 6.0), Sense::hover());
                ui.painter().circle_filled(dot_r.center(), 3.0, fg);
                ui.label(RichText::new(label).size(10.5).strong().color(fg));
            });
        });
}

fn render_google_drive_card(
    ui: &mut egui::Ui,
    state: &mut SettingsModalState,
    action: &mut Option<SettingsModalAction>,
) {
    card_frame().show(ui, |ui| {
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
                        SAGE_GREEN,
                        "Connected",
                    )
                } else {
                    (
                        Color32::from_rgb(0x23, 0x2B, 0x38),
                        theme::TEXT_MUTED,
                        "Disconnected",
                    )
                };
                draw_status_pill_with_dot(ui, lbl, bg, fg);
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
                (None, None) => "Syncs CineVault/cinevault_library.json across devices.".to_string(),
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
        ui.add_space(10.0);

        let avail = ui.available_width();
        if avail >= 480.0 {
            let col_w = (avail - 12.0) * 0.5;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = vec2(12.0, 0.0);
                ui.vertical(|ui| {
                    ui.set_width(col_w);
                    render_masked_input_row(
                        ui,
                        "Google OAuth Client ID",
                        &mut state.google_client_id_input,
                        &mut state.show_google_client_id,
                        "OAuth Client ID (.apps.googleusercontent.com)",
                    );
                });
                ui.vertical(|ui| {
                    ui.set_width(col_w);
                    render_masked_input_row(
                        ui,
                        "Google OAuth Client Secret",
                        &mut state.google_client_secret_input,
                        &mut state.show_google_client_secret,
                        "OAuth Client Secret",
                    );
                });
            });
        } else {
            render_masked_input_row(
                ui,
                "Google OAuth Client ID",
                &mut state.google_client_id_input,
                &mut state.show_google_client_id,
                "Desktop OAuth Client ID (.apps.googleusercontent.com)",
            );
            ui.add_space(8.0);
            render_masked_input_row(
                ui,
                "Google OAuth Client Secret",
                &mut state.google_client_secret_input,
                &mut state.show_google_client_secret,
                "Desktop OAuth Client Secret",
            );
        }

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
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            if state.drive_connected {
                if state.drive_syncing {
                    ui.spinner();
                    ui.add_enabled(false, egui::Button::new("Syncing..."));
                } else {
                    let sync_btn = egui::Button::new(
                        RichText::new("Sync Now")
                            .size(12.0)
                            .strong()
                            .color(MODAL_BG),
                    )
                    .fill(theme::PRIMARY)
                    .corner_radius(CornerRadius::same(7))
                    .min_size(vec2(98.0, 28.0));
                    if ui
                        .add(sync_btn)
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        *action = Some(SettingsModalAction::SyncGoogleDriveNow);
                    }
                }

                let disconnect_btn = egui::Button::new(
                    RichText::new("Disconnect")
                        .size(12.0)
                        .color(theme::TEXT_DANGER),
                )
                .fill(Color32::from_rgb(0x29, 0x16, 0x1B))
                .stroke(Stroke::new(1.0, Color32::from_rgb(0x7F, 0x1D, 0x1D)))
                .corner_radius(CornerRadius::same(7))
                .min_size(vec2(96.0, 28.0));
                if ui
                    .add_enabled(!state.drive_syncing, disconnect_btn)
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    *action = Some(SettingsModalAction::DisconnectGoogleDrive);
                }
            } else if state.drive_connecting {
                ui.spinner();
                ui.add_enabled(false, egui::Button::new("Waiting for Google Login..."));
            } else {
                let connect_btn = egui::Button::new(
                    RichText::new("Connect Google Drive")
                        .size(12.0)
                        .strong()
                        .color(MODAL_BG),
                )
                .fill(theme::PRIMARY)
                .corner_radius(CornerRadius::same(7))
                .min_size(vec2(168.0, 28.0));
                if ui
                    .add(connect_btn)
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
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
                egui::Label::new(RichText::new(err).size(11.5).color(theme::TEXT_DANGER)).wrap(),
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
    card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Application Updates")
                    .size(14.0)
                    .strong()
                    .color(theme::TEXT_PRIMARY),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let mode_lbl = if is_portable { "PORTABLE" } else { "INSTALLED" };
                let (bg, fg, badge_lbl) = match update_status {
                    UpdateStatus::UpToDate => (
                        Color32::from_rgb(0x13, 0x4E, 0x4A),
                        SAGE_GREEN,
                        format!("{mode_lbl} • UP TO DATE"),
                    ),
                    UpdateStatus::Available(_) | UpdateStatus::ReadyToInstall { .. } => (
                        Color32::from_rgba_unmultiplied(232, 176, 75, 42),
                        theme::PRIMARY,
                        format!("{mode_lbl} • UPDATE READY"),
                    ),
                    _ => (
                        Color32::from_rgb(0x1E, 0x3A, 0x8A),
                        theme::BADGE_MOVIE_FG,
                        mode_lbl.to_string(),
                    ),
                };
                theme::draw_badge(ui, &badge_lbl, bg, fg);
            });
        });

        ui.add_space(4.0);
        let version_line = match last_update_check {
            Some(ts) => format!("CineVault v{} · Last checked: {ts}", current_version()),
            None => format!("CineVault v{}", current_version()),
        };

        match update_status {
            UpdateStatus::Idle => {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(version_line)
                            .size(12.0)
                            .color(theme::TEXT_MUTED),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(frosted_outline_button("⟳ Check for Updates", vec2(148.0, 28.0)))
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            *action = Some(SettingsModalAction::CheckForUpdates);
                        }
                    });
                });
            }
            UpdateStatus::Checking => {
                ui.label(
                    RichText::new(version_line)
                        .size(12.0)
                        .color(theme::TEXT_MUTED),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        RichText::new("Checking GitHub Releases...")
                            .size(12.0)
                            .color(theme::TEXT_MUTED),
                    );
                });
            }
            UpdateStatus::UpToDate => {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(version_line)
                                .size(12.0)
                                .color(theme::TEXT_MUTED),
                        );
                        ui.label(
                            RichText::new("Up to date")
                                .size(12.0)
                                .strong()
                                .color(SAGE_GREEN),
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(frosted_outline_button("⟳ Check for Updates", vec2(148.0, 28.0)))
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            *action = Some(SettingsModalAction::CheckForUpdates);
                        }
                    });
                });
            }
            UpdateStatus::Error(err) => {
                ui.label(
                    RichText::new(version_line)
                        .size(12.0)
                        .color(theme::TEXT_MUTED),
                );
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(RichText::new(err).size(11.5).color(theme::TEXT_DANGER))
                        .wrap(),
                );
                ui.add_space(6.0);
                if ui
                    .add(frosted_outline_button("⟳ Check for Updates", vec2(148.0, 28.0)))
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    *action = Some(SettingsModalAction::CheckForUpdates);
                }
            }
            UpdateStatus::Available(info) => {
                ui.label(
                    RichText::new(format!(
                        "Update v{} available — {}",
                        info.version, info.release_name
                    ))
                    .size(12.5)
                    .strong()
                    .color(SAGE_GREEN),
                );
                if !info.release_notes.trim().is_empty() {
                    ui.add_space(6.0);
                    egui::Frame::new()
                        .fill(Color32::from_rgb(0x10, 0x15, 0x1E))
                        .stroke(Stroke::new(1.0, CARD_BORDER))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::same(8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            egui::ScrollArea::vertical()
                                .id_salt("update_release_notes_scroll")
                                .max_height(88.0)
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
                            format!("Download & Install ({size_mb:.1} MB)")
                        } else {
                            "Download & Install".to_string()
                        };
                        let dl_btn = egui::Button::new(
                            RichText::new(dl_label).strong().color(MODAL_BG),
                        )
                        .fill(theme::PRIMARY)
                        .corner_radius(CornerRadius::same(7))
                        .min_size(vec2(180.0, 28.0));
                        if ui.add(dl_btn).clicked() {
                            *action = Some(SettingsModalAction::DownloadUpdate(info.clone()));
                        }
                    }
                    if !info.html_url.is_empty()
                        && ui
                            .add(frosted_outline_button("Open Release Page", vec2(132.0, 28.0)))
                            .clicked()
                    {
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
                        .size(12.0)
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
                    .color(SAGE_GREEN),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let install_btn = egui::Button::new(
                        RichText::new("Install & Restart")
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(Color32::from_rgb(0x05, 0x96, 0x69))
                    .stroke(Stroke::new(1.0, SAGE_GREEN))
                    .corner_radius(CornerRadius::same(7))
                    .min_size(vec2(144.0, 30.0));
                    if ui.add(install_btn).clicked() {
                        *action = Some(SettingsModalAction::InstallUpdate);
                    }
                    if !info.html_url.is_empty()
                        && ui
                            .add(frosted_outline_button("Open Release Page", vec2(132.0, 30.0)))
                            .clicked()
                    {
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
        state.active_tab = SettingsTab::Developer;

        // 1. Default OFF: Developer Options visible, IMDb & TMDB cards hidden
        let mut off_texts = Vec::new();
        for _ in 0..2 {
            let mut off_out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 900.0))),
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
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 900.0))),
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

        // 3. Library & Backup tab exposes Export/Import & Streaming Region
        state.active_tab = SettingsTab::Library;
        let mut lib_texts = Vec::new();
        for _ in 0..2 {
            let mut lib_out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 900.0))),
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
            lib_texts = collect_texts(&lib_out.shapes);
            lib_out.textures_delta.clear();
        }
        assert!(lib_texts.iter().any(|t| t.contains("Export JSON")));
        assert!(lib_texts.iter().any(|t| t.contains("Import JSON")));
        assert!(lib_texts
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
        state.active_tab = SettingsTab::CloudSync;

        let mut disconnected_texts = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 900.0))),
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
        assert!(disconnected_texts.iter().any(|t| t == "Disconnected"));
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
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 900.0))),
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
        let mut state = SettingsModalState::new(&cfg, 513, 35_074_867);

        let mut texts = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 900.0))),
                    ..Default::default()
                },
                |_| {
                    render_settings_modal(
                        &ctx,
                        &mut state,
                        &cfg,
                        &UpdateStatus::UpToDate,
                        Some("Today, 01:17"),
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
            "SETTINGS",
            "Settings — General & Account Sync",
            "General & Updates",
            "Library & Backup",
            "Cloud Sync",
            "Developer Options",
            "Storage & Cache",
            "Interface & Display",
            "About",
            "Application Updates",
            "Library Backup & Region",
            "Google Drive Cross-Device Sync",
            "✓ All configuration changes saved locally to .env",
            "Cancel",
            "Save Settings",
        ] {
            assert!(
                texts.iter().any(|t| t == heading),
                "expected section heading '{heading}' in {texts:?}"
            );
        }

        // Verify Storage & Disk Cache tab renders cache stats & paths cleanly
        state.active_tab = SettingsTab::Storage;
        let mut storage_texts = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 900.0))),
                    ..Default::default()
                },
                |_| {
                    render_settings_modal(
                        &ctx,
                        &mut state,
                        &cfg,
                        &UpdateStatus::UpToDate,
                        Some("Today, 01:17"),
                        false,
                    );
                },
            );
            storage_texts = collect_texts(&out.shapes);
            out.textures_delta.clear();
        }
        assert!(storage_texts.iter().any(|t| t == "Storage & Disk Cache"));
        assert!(storage_texts
            .iter()
            .any(|t| t.contains("513 cached files")));
        assert!(storage_texts.iter().any(|t| t == "Clear Image Cache"));

        // Verify About tab updates header and visible card cleanly
        state.active_tab = SettingsTab::About;
        let mut about_texts = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 900.0))),
                    ..Default::default()
                },
                |_| {
                    render_settings_modal(
                        &ctx,
                        &mut state,
                        &cfg,
                        &UpdateStatus::UpToDate,
                        Some("Today, 01:17"),
                        false,
                    );
                },
            );
            about_texts = collect_texts(&out.shapes);
            out.textures_delta.clear();
        }
        assert!(about_texts
            .iter()
            .any(|t| t == "Settings — About CineVault"));
        assert!(about_texts
            .iter()
            .any(|t| t == "Personal Cinema Archive — Local-First Rust Desktop Edition"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn collect_text_rects(shapes: &[egui::epaint::ClippedShape]) -> Vec<(String, egui::Rect)> {
        fn walk(shape: &egui::epaint::Shape, out: &mut Vec<(String, egui::Rect)>) {
            match shape {
                egui::epaint::Shape::Vec(items) => {
                    for item in items {
                        walk(item, out);
                    }
                }
                egui::epaint::Shape::Text(ts) => {
                    let txt = ts.galley.text().trim().to_string();
                    if !txt.is_empty() {
                        out.push((txt, ts.visual_bounding_rect()));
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
    fn settings_sidebar_tabs_stack_vertically_without_overlap() {
        let dir = std::env::temp_dir().join("cinevault_test_settings_sidebar_stack");
        let _ = std::fs::create_dir_all(&dir);

        let tab_labels = [
            "General & Updates",
            "Library & Backup",
            "Cloud Sync",
            "Developer Options",
            "Storage & Cache",
            "Interface & Display",
            "About",
        ];

        for screen_size in [egui::vec2(1360.0, 860.0), egui::vec2(1024.0, 680.0)] {
            let cfg = crate::config::AppConfig::load_from_dir(dir.clone());
            let mut state = SettingsModalState::new(&cfg, 0, 0);

            let ctx = egui::Context::default();
            let mut last_shapes = Vec::new();
            for _ in 0..2 {
                let mut out = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            screen_size,
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        let _ = render_settings_modal(
                            ui.ctx(),
                            &mut state,
                            &cfg,
                            &UpdateStatus::UpToDate,
                            Some("Today, 01:17"),
                            false,
                        );
                    },
                );
                out.textures_delta.clear();
                last_shapes = out.shapes;
            }

            let modal_w = (screen_size.x - 48.0).clamp(620.0, 860.0);
            let modal_h = (screen_size.y - 64.0).clamp(420.0, 560.0);
            let modal_top = (screen_size.y - modal_h) * 0.5;
            let sidebar_right = (screen_size.x - modal_w) * 0.5 + 224.0;

            let text_rects = collect_text_rects(&last_shapes);

            let brand_rect = text_rects
                .iter()
                .find(|(t, r)| t == "CineVault" && r.max.x < sidebar_right)
                .map(|(_, r)| *r)
                .expect("CineVault branding should render inside left sidebar");
            let settings_rect = text_rects
                .iter()
                .find(|(t, r)| t == "SETTINGS" && r.max.x < sidebar_right)
                .map(|(_, r)| *r)
                .expect("SETTINGS subtitle should render inside left sidebar");

            assert!(
                brand_rect.top() < modal_top + 90.0,
                "CineVault branding should be near top of modal (got y={}, modal_top={})",
                brand_rect.top(),
                modal_top
            );
            assert!(
                settings_rect.top() < modal_top + 90.0 && settings_rect.top() > brand_rect.top(),
                "SETTINGS label should appear just below CineVault near top (got y={}, brand_y={}, modal_top={})",
                settings_rect.top(),
                brand_rect.top(),
                modal_top
            );

            let mut tab_ys = Vec::with_capacity(tab_labels.len());
            for label in tab_labels {
                let rect = text_rects
                    .iter()
                    .find(|(t, r)| t == label && r.max.x < sidebar_right)
                    .map(|(_, r)| *r)
                    .unwrap_or_else(|| {
                        panic!(
                            "Sidebar tab '{label}' missing or outside sidebar (sidebar_right={sidebar_right})"
                        )
                    });
                assert!(
                    rect.max.x < sidebar_right,
                    "Sidebar tab '{label}' max.x ({}) must be < sidebar_right ({})",
                    rect.max.x,
                    sidebar_right
                );
                tab_ys.push((label, rect.center().y));
            }

            for pair in tab_ys.windows(2) {
                let (prev_label, prev_y) = pair[0];
                let (next_label, next_y) = pair[1];
                assert!(
                    next_y - prev_y >= 28.0,
                    "Expected '{next_label}' (y={next_y}) to stack at least 28px below '{prev_label}' (y={prev_y}) at {screen_size:?}"
                );
            }
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
