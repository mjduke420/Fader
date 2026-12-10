//! Colours and the dark look of the interface.

use eframe::egui::{self, Color32};

pub const PANEL: Color32 = Color32::from_rgb(0x35, 0x3b, 0x41);
pub const WINDOW: Color32 = Color32::from_rgb(0x3c, 0x43, 0x4a);
pub const WELL: Color32 = Color32::from_rgb(0x24, 0x28, 0x2c);
pub const ROW_LIGHT: Color32 = Color32::from_rgb(0x34, 0x3b, 0x42);
pub const ROW_DARK: Color32 = Color32::from_rgb(0x2c, 0x32, 0x38);
pub const GRID: Color32 = Color32::from_rgb(0x22, 0x26, 0x2a);
pub const GRID_STRONG: Color32 = Color32::from_rgb(0x14, 0x17, 0x1a);
pub const TEXT: Color32 = Color32::from_rgb(0xd5, 0xdb, 0xe0);
pub const TEXT_DIM: Color32 = Color32::from_rgb(0x8d, 0x97, 0xa0);
pub const ACCENT: Color32 = Color32::from_rgb(0xff, 0x9a, 0x2e);
pub const NOTE: Color32 = Color32::from_rgb(0x9f, 0xd9, 0x8b);
pub const PLAYHEAD: Color32 = Color32::from_rgb(0x7d, 0xe0, 0x6a);
pub const RECORD: Color32 = Color32::from_rgb(0xe5, 0x4b, 0x4b);
pub const LED_ON: Color32 = Color32::from_rgb(0x8c, 0xe0, 0x5a);
pub const LED_OFF: Color32 = Color32::from_rgb(0x4a, 0x52, 0x58);
/// Step buttons alternate colour every beat, so the beats are easy to count.
pub const STEP_OFF: [Color32; 2] = [
    Color32::from_rgb(0x5c, 0x66, 0x6d),
    Color32::from_rgb(0x74, 0x5a, 0x5c),
];
pub const STEP_ON: [Color32; 2] = [
    Color32::from_rgb(0xd9, 0xe1, 0xe6),
    Color32::from_rgb(0xf0, 0xc9, 0xc4),
];
pub const WHITE_KEY: Color32 = Color32::from_rgb(0xe4, 0xe7, 0xea);
pub const BLACK_KEY: Color32 = Color32::from_rgb(0x2a, 0x2e, 0x32);

pub fn stroke(width: f32, colour: Color32) -> egui::Stroke {
    egui::Stroke::new(width, colour)
}

pub fn apply(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = PANEL;
    visuals.window_fill = WINDOW;
    visuals.extreme_bg_color = WELL;
    visuals.selection.bg_fill = Color32::from_rgb(0xa8, 0x62, 0x18);
    visuals.override_text_color = Some(TEXT);
    ctx.set_visuals(visuals);
}
