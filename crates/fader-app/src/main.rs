//! Fader: a pattern-based digital audio workstation.

mod app;
mod audio;
mod browser;
mod config;
mod input;
mod mixer;
mod panels;
mod piano_roll;
mod playlist;
mod rack;
mod theme;
mod toolbar;
mod widgets;

use std::path::PathBuf;

fn main() -> eframe::Result {
    // `--screenshot <file.png>` saves a picture of the window and exits; used
    // to check the interface without a person at the screen.
    let args: Vec<String> = std::env::args().collect();
    let screenshot = args
        .iter()
        .position(|a| a == "--screenshot")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from);

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Fader")
            .with_inner_size([1500.0, 900.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Fader",
        options,
        Box::new(move |cc| Ok(Box::new(app::FaderApp::new(cc, screenshot)))),
    )
}
