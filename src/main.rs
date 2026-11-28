// 릴리스 빌드에서 콘솔 창 숨기기
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod apply;
mod config;
mod fonts;
mod loader;
mod model;
mod photo;
mod scan;
mod video;
mod xmp;

fn main() -> eframe::Result {
    let opts = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default().with_title("쎈스컬 Sense Cull").with_inner_size([1440.0, 900.0]).with_min_inner_size([900.0, 600.0]),
        ..Default::default()
    };
    eframe::run_native("Sense Cull", opts, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
}
