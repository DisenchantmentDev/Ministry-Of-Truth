//! Native entry point for Ministry of Truth.

#![warn(clippy::all, rust_2018_idioms)]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")] // hide console window on Windows in release

// When compiling natively:
#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    use ministry_of_truth::Application;
    env_logger::init(); // Log to stderr (if you run with `RUST_LOG=debug`).

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1100.0, 720.0])
            .with_min_inner_size([640.0, 440.0])
            .with_icon(
                // NOTE: Adding an icon is optional
                eframe::icon_data::from_png_bytes(
                    &include_bytes!("../assets/Imperia_Eagle.png")[..],
                )
                .expect("Failed to load icon"),
            )
            .with_app_id("ministry-of-truth"),
        ..Default::default()
    };
    eframe::run_native(
        "Ministry Of Truth",
        native_options,
        Box::new(|cc| Ok(Box::new(Application::new(cc)))),
    )
}
