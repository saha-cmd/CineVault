#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod db;
mod google_drive;
mod image_cache;
mod imdb;
mod media_service;
mod models;
mod tmdb;
mod trailer_player;
mod ui;
mod updater;

use ui::app::CineVaultApp;

fn load_app_icon() -> Option<egui::IconData> {
    let bytes = include_bytes!("../assets/cinevault_logo.png");
    let img = image::load_from_memory(bytes).ok()?.into_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}

fn main() {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("CineVault")
        .with_decorations(false)
        .with_maximized(false)
        .with_inner_size([1360.0, 860.0])
        .with_min_inner_size([1024.0, 680.0]);
    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        persist_window: false,
        ..Default::default()
    };

    if let Err(err) = eframe::run_native(
        "CineVault",
        options,
        Box::new(|cc| Ok(Box::new(CineVaultApp::new(cc)?))),
    ) {
        let msg = format!("CineVault failed to start:\n{err}");
        eprintln!("{msg}");
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("CineVault Startup Error")
            .set_description(&msg)
            .show();
    }
}
