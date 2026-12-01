mod app;
mod catalog;
mod enrich;
mod generator;
mod jow;
mod llm;
mod preview;
mod store;
mod theme;
mod web;

use eframe::egui;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Jow Menus")
            .with_inner_size([1280.0, 840.0])
            .with_min_inner_size([900.0, 600.0])
            // Icône vide : eframe garde alors celle du paquet (AppIcon.icns) au lieu de la sienne.
            .with_icon(std::sync::Arc::new(egui::IconData::default())),
        ..Default::default()
    };
    eframe::run_native(
        "Jow Menus",
        options,
        Box::new(|cc| {
            egui_extras::install_image_loaders(&cc.egui_ctx);
            theme::install(&cc.egui_ctx);
            if let Some(t) = preview::Preview::theme() {
                cc.egui_ctx.set_theme(t);
            }
            Ok(Box::new(app::App::new()))
        }),
    )
}
