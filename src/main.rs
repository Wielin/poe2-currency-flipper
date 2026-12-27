#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;

use eframe::egui;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 860.0])
            .with_min_inner_size([900.0, 560.0]),
        ..Default::default()
    };
    eframe::run_native(
        "POE2 Flipper",
        options,
        Box::new(|cc| match app::FlipperApp::new(&cc.egui_ctx) {
            Ok(app) => Ok(Box::new(app)),
            Err(message) => Ok(Box::new(app::StartupError(message))),
        }),
    )
}
