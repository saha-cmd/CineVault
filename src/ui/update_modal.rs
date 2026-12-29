use crate::ui::theme;
use crate::updater::{current_version, PendingWhatsNew, ReleaseInfo};
use egui::text::LayoutJob;
use egui::{
    vec2, Align, Align2, Color32, CornerRadius, CursorIcon, FontFamily, FontId, Key, Layout,
    Margin, Order, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, TextFormat,
};

const MODAL_BG: Color32 = Color32::from_rgb(0x0D, 0x10, 0x17);
const MODAL_BORDER: Color32 = Color32::from_rgb(0x25, 0x2E, 0x3D);
const INNER_CARD_BG: Color32 = Color32::from_rgb(0x12, 0x16, 0x20);
const INNER_CARD_BORDER: Color32 = Color32::from_rgb(0x20, 0x27, 0x36);
const PROGRESS_TRACK_BG: Color32 = Color32::from_rgb(0x1B, 0x22, 0x30);
const CODE_PILL_BG: Color32 = Color32::from_rgb(0x1D, 0x25, 0x35);
const TEXT_BODY: Color32 = Color32::from_rgb(0xCB, 0xD5, 0xE1);
const TEXT_HEADER: Color32 = Color32::from_rgb(0xF1, 0xF5, 0xF9);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateModalState {
    Available(ReleaseInfo),
    Downloading {
        info: ReleaseInfo,
        downloaded_bytes: u64,
        total_bytes: u64,
    },
    Installing(ReleaseInfo),
    WhatsNew(PendingWhatsNew),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateModalAction {
    DownloadAndInstall(ReleaseInfo),
    RemindMeLater,
    SkipThisVersion(String),
    CancelDownload,
    DismissWhatsNew,
}

pub fn render_update_modal(
    ctx: &egui::Context,
    state: &UpdateModalState,
) -> Option<UpdateModalAction> {
    let mut action: Option<UpdateModalAction> = None;

    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        match state {
            UpdateModalState::Available(_) => return Some(UpdateModalAction::RemindMeLater),
            UpdateModalState::WhatsNew(_) => return Some(UpdateModalAction::DismissWhatsNew),
            UpdateModalState::Downloading { .. } | UpdateModalState::Installing(_) => {}
        }
    }

    let screen = ctx.viewport_rect();

    // Dimmed full-screen scrim behind the modal
    egui::Area::new(egui::Id::unique("update_modal_backdrop"))
        .order(Order::Middle)
        .fixed_pos(Pos2::ZERO)
        .show(ctx, |ui| {
            let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(
                rect,
                CornerRadius::ZERO,
                Color32::from_rgba_unmultiplied(6, 9, 14, 175),
            );
            if resp.clicked() {
                match state {
                    UpdateModalState::Available(_) => {
                        action = Some(UpdateModalAction::RemindMeLater);
                    }
                    UpdateModalState::WhatsNew(_) => {
                        action = Some(UpdateModalAction::DismissWhatsNew);
                    }
                    UpdateModalState::Downloading { .. } | UpdateModalState::Installing(_) => {}
                }
            }
        });

    let modal_w = (screen.width() - 48.0).clamp(420.0, 560.0);

    egui::Window::new("update_modal_window")
        .order(Order::Foreground)
        .interactable(true)
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .min_width(modal_w)
        .max_width(modal_w)
        .frame(
            egui::Frame::new()
                .fill(MODAL_BG)
                .stroke(Stroke::new(1.0, MODAL_BORDER))
                .corner_radius(CornerRadius::same(14))
                .shadow(egui::epaint::Shadow {
                    offset: [0, 12],
                    blur: 32,
                    spread: 2,
                    color: Color32::from_rgba_unmultiplied(0, 0, 0, 160),
                })
                .inner_margin(Margin::same(22)),
        )
        .show(ctx, |ui| {
            ui.set_width((modal_w - 44.0).max(320.0));
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);

            match state {
                UpdateModalState::Available(info) => {
                    render_available_modal(ui, info, &mut action);
                }
                UpdateModalState::Downloading {
                    info,
                    downloaded_bytes,
                    total_bytes,
                } => {
                    render_downloading_modal(
                        ui,
                        info,
                        *downloaded_bytes,
                        *total_bytes,
                        &mut action,
                    );
                }
                UpdateModalState::Installing(info) => {
                    render_installing_modal(ui, info);
                }
                UpdateModalState::WhatsNew(pending) => {
                    render_whats_new_modal(ui, pending, &mut action);
                }
            }
        });

    action
}

fn render_close_x_button(ui: &mut egui::Ui) -> egui::Response {
    let (close_rect, close_resp) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
    let close_resp = close_resp.on_hover_cursor(CursorIcon::PointingHand);
    let hovered = close_resp.hovered();
    ui.painter().rect(
        close_rect,
        CornerRadius::same(13),
        if hovered {
            Color32::from_rgb(0x21, 0x28, 0x36)
        } else {
            Color32::from_rgb(0x15, 0x1A, 0x24)
        },
        Stroke::new(
            1.0,
            if hovered {
                theme::PRIMARY
            } else {
                MODAL_BORDER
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
        [cc + vec2(-3.8, -3.8), cc + vec2(3.8, 3.8)],
        Stroke::new(1.4, x_col),
    );
    ui.painter().line_segment(
        [cc + vec2(3.8, -3.8), cc + vec2(-3.8, 3.8)],
        Stroke::new(1.4, x_col),
    );
    close_resp
}

fn render_gold_pill_badge(ui: &mut egui::Ui, label: &str) {
    egui::Frame::new()
        .fill(Color32::from_rgba_unmultiplied(232, 176, 75, 30))
        .stroke(Stroke::new(
            1.0,
            Color32::from_rgba_unmultiplied(232, 176, 75, 110),
        ))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(9, 3))
        .show(ui, |ui| {
            ui.label(
                RichText::new(label)
                    .size(11.5)
                    .strong()
                    .color(theme::PRIMARY),
            );
        });
}

fn render_secondary_dark_button(ui: &mut egui::Ui, label: &str, min_size: egui::Vec2) -> egui::Response {
    let btn = egui::Button::new(
        RichText::new(label)
            .size(12.5)
            .color(theme::TEXT_NAV_INACTIVE),
    )
    .fill(Color32::from_rgb(0x16, 0x1C, 0x28))
    .stroke(Stroke::new(1.0, MODAL_BORDER))
    .corner_radius(CornerRadius::same(8))
    .min_size(min_size);
    ui.add(btn).on_hover_cursor(CursorIcon::PointingHand)
}

fn render_primary_gold_button(ui: &mut egui::Ui, label: &str, min_size: egui::Vec2) -> egui::Response {
    let btn = egui::Button::new(
        RichText::new(label)
            .size(13.0)
            .strong()
            .color(theme::PRIMARY_TEXT),
    )
    .fill(theme::PRIMARY)
    .stroke(Stroke::new(1.0, theme::PRIMARY_HOVER))
    .corner_radius(CornerRadius::same(8))
    .min_size(min_size);
    ui.add(btn).on_hover_cursor(CursorIcon::PointingHand)
}

fn render_available_modal(
    ui: &mut egui::Ui,
    info: &ReleaseInfo,
    action: &mut Option<UpdateModalAction>,
) {
    // Eyebrow + header row
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 3.0);
            ui.label(
                RichText::new("SOFTWARE UPDATE")
                    .size(11.0)
                    .strong()
                    .color(theme::PRIMARY),
            );
            ui.label(
                RichText::new("Update Available")
                    .size(22.0)
                    .strong()
                    .color(theme::TEXT_PRIMARY),
            );
        });

        ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
            if render_close_x_button(ui).clicked() {
                *action = Some(UpdateModalAction::RemindMeLater);
            }
        });
    });

    ui.add_space(10.0);

    // Version & size strip
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 0.0);
        ui.label(
            RichText::new(format!("v{}  →", current_version()))
                .size(13.0)
                .color(theme::TEXT_MUTED),
        );
        render_gold_pill_badge(ui, &format!("v{}", info.version));

        if info.asset_size_bytes > 0 {
            let size_mb = info.asset_size_bytes as f64 / (1024.0 * 1024.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("{size_mb:.1} MB"))
                        .size(12.5)
                        .color(theme::TEXT_MUTED),
                );
            });
        }
    });

    ui.add_space(14.0);

    ui.label(
        RichText::new(format!("WHAT'S NEW IN V{}", info.version))
            .size(11.0)
            .strong()
            .color(theme::TEXT_MUTED),
    );
    ui.add_space(6.0);

    render_release_notes(ui, &info.release_notes, "update_available_notes_scroll");

    ui.add_space(18.0);

    // Action footer
    ui.horizontal(|ui| {
        let skip_btn = egui::Button::new(
            RichText::new("Skip this version")
                .size(12.0)
                .color(theme::TEXT_MUTED),
        )
        .fill(Color32::TRANSPARENT)
        .stroke(Stroke::NONE)
        .min_size(vec2(104.0, 32.0));
        if ui
            .add(skip_btn)
            .on_hover_cursor(CursorIcon::PointingHand)
            .clicked()
        {
            *action = Some(UpdateModalAction::SkipThisVersion(info.version.clone()));
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing = vec2(10.0, 0.0);

            if !info.asset_download_url.trim().is_empty() {
                if render_primary_gold_button(ui, "Download & Install", vec2(154.0, 34.0)).clicked()
                {
                    *action = Some(UpdateModalAction::DownloadAndInstall(info.clone()));
                }
            } else if !info.html_url.trim().is_empty()
                && render_primary_gold_button(ui, "Open Release Page", vec2(154.0, 34.0)).clicked()
            {
                let _ = open::that(&info.html_url);
                *action = Some(UpdateModalAction::RemindMeLater);
            }

            if render_secondary_dark_button(ui, "Remind me Later", vec2(128.0, 34.0)).clicked() {
                *action = Some(UpdateModalAction::RemindMeLater);
            }
        });
    });
}

fn render_downloading_modal(
    ui: &mut egui::Ui,
    info: &ReleaseInfo,
    downloaded_bytes: u64,
    total_bytes: u64,
    action: &mut Option<UpdateModalAction>,
) {
    ui.label(
        RichText::new("DOWNLOADING & PREPARING INSTALL")
            .size(11.0)
            .strong()
            .color(theme::PRIMARY),
    );
    ui.add_space(4.0);
    ui.label(
        RichText::new(format!("Downloading CineVault v{}", info.version))
            .size(21.0)
            .strong()
            .color(theme::TEXT_PRIMARY),
    );
    ui.add_space(6.0);
    ui.add(
        egui::Label::new(
            RichText::new(
                "CineVault will install the update and relaunch automatically once finished.",
            )
            .size(13.0)
            .color(theme::TEXT_MUTED),
        )
        .wrap(),
    );

    ui.add_space(18.0);

    let dl_mb = downloaded_bytes as f64 / (1024.0 * 1024.0);
    let (frac, left_text, pct_text) = if total_bytes > 0 {
        let f = (downloaded_bytes as f32 / total_bytes as f32).clamp(0.0, 1.0);
        let total_mb = total_bytes as f64 / (1024.0 * 1024.0);
        (
            f,
            format!("{dl_mb:.1} MB / {total_mb:.1} MB"),
            format!("{:.0}%", f * 100.0),
        )
    } else {
        (0.0, format!("{dl_mb:.1} MB downloaded"), "…".to_string())
    };

    ui.horizontal(|ui| {
        ui.label(RichText::new(left_text).size(12.5).color(TEXT_BODY));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(pct_text)
                    .size(12.5)
                    .strong()
                    .color(theme::PRIMARY),
            );
        });
    });

    ui.add_space(8.0);

    // Sleek Noir Gold rounded progress bar
    let bar_w = ui.available_width();
    let (bar_rect, _) = ui.allocate_exact_size(vec2(bar_w, 10.0), Sense::hover());
    ui.painter()
        .rect_filled(bar_rect, CornerRadius::same(5), PROGRESS_TRACK_BG);
    if frac > 0.0 {
        let fill_w = (bar_rect.width() * frac).max(10.0).min(bar_rect.width());
        let fill_rect = Rect::from_min_size(bar_rect.min, vec2(fill_w, bar_rect.height()));
        ui.painter()
            .rect_filled(fill_rect, CornerRadius::same(5), theme::PRIMARY);
    }

    ui.add_space(20.0);

    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if render_secondary_dark_button(ui, "Cancel", vec2(98.0, 34.0)).clicked() {
            *action = Some(UpdateModalAction::CancelDownload);
        }
    });
}

fn render_installing_modal(ui: &mut egui::Ui, info: &ReleaseInfo) {
    ui.label(
        RichText::new("INSTALLING UPDATE")
            .size(11.0)
            .strong()
            .color(theme::PRIMARY),
    );
    ui.add_space(4.0);
    ui.label(
        RichText::new(format!("Installing CineVault v{}", info.version))
            .size(21.0)
            .strong()
            .color(theme::TEXT_PRIMARY),
    );
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = vec2(10.0, 0.0);
        ui.spinner();
        ui.label(
            RichText::new("Launching automatic installer...")
                .size(13.0)
                .color(theme::TEXT_MUTED),
        );
    });
}

fn render_whats_new_modal(
    ui: &mut egui::Ui,
    pending: &PendingWhatsNew,
    action: &mut Option<UpdateModalAction>,
) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 3.0);
            ui.label(
                RichText::new("UPDATED TO LATEST VERSION")
                    .size(11.0)
                    .strong()
                    .color(theme::TEXT_SUCCESS),
            );
            ui.label(
                RichText::new("What's New in CineVault")
                    .size(22.0)
                    .strong()
                    .color(theme::TEXT_PRIMARY),
            );
        });

        ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
            if render_close_x_button(ui).clicked() {
                *action = Some(UpdateModalAction::DismissWhatsNew);
            }
        });
    });

    ui.add_space(10.0);

    let title_str = if pending.release_name.trim().is_empty() {
        format!("CineVault Desktop v{}", pending.version)
    } else {
        pending.release_name.trim().to_string()
    };

    let avail_w = ui.available_width();
    ui.horizontal(|ui| {
        let pill_reserve = 82.0;
        let max_title_w = (avail_w - pill_reserve).max(160.0);
        ui.add_sized(
            vec2(max_title_w, 22.0),
            egui::Label::new(
                RichText::new(title_str)
                    .size(14.0)
                    .strong()
                    .color(TEXT_HEADER),
            )
            .truncate(),
        );

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            render_gold_pill_badge(ui, &format!("v{}", pending.version));
        });
    });

    ui.add_space(12.0);

    render_release_notes(ui, &pending.release_notes, "whats_new_notes_scroll");

    ui.add_space(18.0);

    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("CineVault Windows v{}", pending.version))
                .size(12.0)
                .color(theme::TEXT_MUTED),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if render_primary_gold_button(ui, "Got It", vec2(116.0, 34.0)).clicked() {
                *action = Some(UpdateModalAction::DismissWhatsNew);
            }
        });
    });
}

pub fn render_release_notes(ui: &mut egui::Ui, notes: &str, scroll_id: &str) {
    let card_w = ui.available_width();
    egui::Frame::new()
        .fill(INNER_CARD_BG)
        .stroke(Stroke::new(1.0, INNER_CARD_BORDER))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.set_width((card_w - 28.0).max(200.0));
            egui::ScrollArea::vertical()
                .id_salt(scroll_id)
                .max_height(250.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.set_width((card_w - 36.0).max(190.0));
                    ui.spacing_mut().item_spacing = vec2(0.0, 5.0);

                    let trimmed_all = notes.trim();
                    if trimmed_all.is_empty() {
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "Bug fixes, stability improvements, and general polish.",
                                )
                                .size(13.0)
                                .color(TEXT_BODY),
                            )
                            .wrap(),
                        );
                        return;
                    }

                    for (idx, raw_line) in trimmed_all.lines().enumerate() {
                        let line = raw_line.trim_end_matches('\r').trim();
                        if line.is_empty() {
                            ui.add_space(4.0);
                            continue;
                        }

                        if let Some(heading) = line
                            .strip_prefix("### ")
                            .or_else(|| line.strip_prefix("## "))
                            .or_else(|| line.strip_prefix("# "))
                        {
                            if idx > 0 {
                                ui.add_space(6.0);
                            }
                            ui.add(
                                egui::Label::new(
                                    RichText::new(heading.trim())
                                        .size(15.0)
                                        .strong()
                                        .color(TEXT_HEADER),
                                )
                                .wrap(),
                            );
                            ui.add_space(1.0);
                            continue;
                        }

                        if let Some(bullet) =
                            line.strip_prefix("- ").or_else(|| line.strip_prefix("* "))
                        {
                            ui.horizontal_top(|ui| {
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new("•")
                                        .size(14.0)
                                        .strong()
                                        .color(theme::PRIMARY),
                                );
                                ui.add_space(7.0);
                                let job = build_inline_markdown_job(bullet.trim(), TEXT_BODY, 13.0);
                                ui.add(egui::Label::new(job).wrap());
                            });
                            continue;
                        }

                        let job = build_inline_markdown_job(line, TEXT_BODY, 13.0);
                        ui.add(egui::Label::new(job).wrap());
                    }
                });
        });
}

fn build_inline_markdown_job(text: &str, base_color: Color32, size: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    let normal_fmt = TextFormat {
        font_id: FontId::new(size, FontFamily::Proportional),
        color: base_color,
        ..Default::default()
    };
    let bold_fmt = TextFormat {
        font_id: FontId::new(size, theme::brand_bold_font_family()),
        color: Color32::WHITE,
        ..Default::default()
    };
    let code_fmt = TextFormat {
        font_id: FontId::new((size - 0.5).max(10.0), FontFamily::Monospace),
        color: TEXT_HEADER,
        background: CODE_PILL_BG,
        ..Default::default()
    };

    let mut rest = text;
    while !rest.is_empty() {
        let bold_idx = rest.find("**");
        let code_idx = rest.find('`');

        match (bold_idx, code_idx) {
            (Some(b), Some(c)) if b <= c => {
                if let Some(end_rel) = rest[b + 2..].find("**") {
                    if b > 0 {
                        job.append(&rest[..b], 0.0, normal_fmt.clone());
                    }
                    job.append(&rest[b + 2..b + 2 + end_rel], 0.0, bold_fmt.clone());
                    rest = &rest[b + 2 + end_rel + 2..];
                    continue;
                }
            }
            (Some(b), None) => {
                if let Some(end_rel) = rest[b + 2..].find("**") {
                    if b > 0 {
                        job.append(&rest[..b], 0.0, normal_fmt.clone());
                    }
                    job.append(&rest[b + 2..b + 2 + end_rel], 0.0, bold_fmt.clone());
                    rest = &rest[b + 2 + end_rel + 2..];
                    continue;
                }
            }
            (_, Some(c)) => {
                if let Some(end_rel) = rest[c + 1..].find('`') {
                    if c > 0 {
                        job.append(&rest[..c], 0.0, normal_fmt.clone());
                    }
                    job.append(&rest[c + 1..c + 1 + end_rel], 0.0, code_fmt.clone());
                    rest = &rest[c + 1 + end_rel + 1..];
                    continue;
                }
            }
            _ => {}
        }

        // Fallback when no matched closing marker exists: consume up to next marker + 1 char or all
        let next_pos = match (bold_idx, code_idx) {
            (Some(b), Some(c)) => b.min(c) + 1,
            (Some(b), None) => b + 2,
            (None, Some(c)) => c + 1,
            (None, None) => rest.len(),
        };
        let split_at = next_pos.min(rest.len());
        job.append(&rest[..split_at], 0.0, normal_fmt.clone());
        rest = &rest[split_at..];
    }

    job
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton, RawInput, Shape};

    fn sample_release() -> ReleaseInfo {
        ReleaseInfo {
            version: "0.1.21".to_string(),
            tag_name: "v0.1.21".to_string(),
            release_name: "CineVault v0.1.21 — Hands-Free Updates".to_string(),
            release_notes: "## Highlights\n- **Zero-Click Installer**: Runs `msiexec.exe` passively.\n- Automatic relaunch after update.\n\n### Fixes\n* Faster startup".to_string(),
            published_at: "2026-12-29T00:00:00Z".to_string(),
            html_url: "https://github.com/saha-cmd/CineVault/releases/tag/v0.1.21".to_string(),
            asset_name: "CineVault-0.1.21-x64.msi".to_string(),
            asset_download_url: "https://example.com/CineVault-0.1.21-x64.msi".to_string(),
            asset_size_bytes: 8_388_608,
            is_msi: true,
        }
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
                    let txt = ts.galley.text().to_string();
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

    fn click_label(
        ctx: &egui::Context,
        state: &UpdateModalState,
        label_substr: &str,
    ) -> Option<UpdateModalAction> {
        let mut rects = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 900.0))),
                    ..Default::default()
                },
                |_| {
                    let _ = render_update_modal(ctx, state);
                },
            );
            rects = collect_text_rects(&out.shapes);
            out.textures_delta.clear();
        }

        let target = rects
            .iter()
            .find(|(t, _)| t.contains(label_substr))
            .map(|(_, r)| r.center())
            .unwrap_or_else(|| {
                let all_labels: Vec<&str> = rects.iter().map(|(t, _)| t.as_str()).collect();
                panic!("Label containing '{label_substr}' not found in {all_labels:?}");
            });

        let mut down_out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 900.0))),
                events: vec![
                    Event::PointerMoved(target),
                    Event::PointerButton {
                        pos: target,
                        button: PointerButton::Primary,
                        pressed: true,
                        modifiers: Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |_| {
                let _ = render_update_modal(ctx, state);
            },
        );
        down_out.textures_delta.clear();

        let mut captured = None;
        let mut up_out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 900.0))),
                events: vec![
                    Event::PointerMoved(target),
                    Event::PointerButton {
                        pos: target,
                        button: PointerButton::Primary,
                        pressed: false,
                        modifiers: Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |_| {
                captured = render_update_modal(ctx, state);
            },
        );
        up_out.textures_delta.clear();
        captured
    }

    #[test]
    fn available_modal_renders_and_emits_actions() {
        let info = sample_release();
        let state = UpdateModalState::Available(info.clone());

        let ctx1 = egui::Context::default();
        theme::apply_theme(&ctx1);
        assert_eq!(
            click_label(&ctx1, &state, "Download & Install"),
            Some(UpdateModalAction::DownloadAndInstall(info.clone()))
        );

        let ctx2 = egui::Context::default();
        theme::apply_theme(&ctx2);
        assert_eq!(
            click_label(&ctx2, &state, "Remind me Later"),
            Some(UpdateModalAction::RemindMeLater)
        );

        let ctx3 = egui::Context::default();
        theme::apply_theme(&ctx3);
        assert_eq!(
            click_label(&ctx3, &state, "Skip this version"),
            Some(UpdateModalAction::SkipThisVersion("0.1.21".to_string()))
        );
    }

    #[test]
    fn downloading_modal_renders_progress_and_emits_cancel() {
        let info = sample_release();
        let state = UpdateModalState::Downloading {
            info,
            downloaded_bytes: 4_194_304,
            total_bytes: 8_388_608,
        };

        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);

        let mut texts = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 900.0))),
                    ..Default::default()
                },
                |_| {
                    let _ = render_update_modal(&ctx, &state);
                },
            );
            texts = collect_text_rects(&out.shapes)
                .into_iter()
                .map(|(t, _)| t)
                .collect();
            out.textures_delta.clear();
        }

        assert!(texts.iter().any(|t| t == "Downloading CineVault v0.1.21"));
        assert!(texts.iter().any(|t| t == "4.0 MB / 8.0 MB"));
        assert!(texts.iter().any(|t| t == "50%"));

        assert_eq!(
            click_label(&ctx, &state, "Cancel"),
            Some(UpdateModalAction::CancelDownload)
        );
    }

    #[test]
    fn whats_new_modal_renders_changelog_and_emits_dismiss() {
        let pending = PendingWhatsNew {
            version: "0.1.21".to_string(),
            release_name: "CineVault v0.1.21 — Hands-Free Updates".to_string(),
            release_notes: "## Highlights\n- **Zero-Click**: Passive `msiexec.exe` install."
                .to_string(),
            published_at: "2026-12-29T00:00:00Z".to_string(),
        };
        let state = UpdateModalState::WhatsNew(pending);

        let ctx = egui::Context::default();
        theme::apply_theme(&ctx);

        let mut texts = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 900.0))),
                    ..Default::default()
                },
                |_| {
                    let _ = render_update_modal(&ctx, &state);
                },
            );
            texts = collect_text_rects(&out.shapes)
                .into_iter()
                .map(|(t, _)| t)
                .collect();
            out.textures_delta.clear();
        }

        assert!(texts.iter().any(|t| t == "What's New in CineVault"));
        assert!(texts.iter().any(|t| t == "CineVault Windows v0.1.21"));
        assert!(texts.iter().any(|t| t == "Highlights"));

        assert_eq!(
            click_label(&ctx, &state, "Got It"),
            Some(UpdateModalAction::DismissWhatsNew)
        );
    }
}
