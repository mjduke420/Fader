//! Colours and the dark look of the interface.

use eframe::egui::{self, Color32};

pub const PANEL: Color32 = Color32::from_rgb(0x10, 0x12, 0x16);
pub const WINDOW: Color32 = Color32::from_rgb(0x15, 0x17, 0x1c);
pub const WELL: Color32 = Color32::from_rgb(0x07, 0x08, 0x0a);
pub const ROW_LIGHT: Color32 = Color32::from_rgb(0x1b, 0x1e, 0x24);
pub const ROW_DARK: Color32 = Color32::from_rgb(0x16, 0x18, 0x1d);
pub const GRID: Color32 = Color32::from_rgb(0x1b, 0x1d, 0x22);
pub const GRID_STRONG: Color32 = Color32::from_rgb(0x07, 0x08, 0x0a);
pub const TEXT: Color32 = Color32::from_rgb(0xd8, 0xdb, 0xe2);
pub const TEXT_DIM: Color32 = Color32::from_rgb(0x7d, 0x84, 0x94);
pub const ACCENT: Color32 = Color32::from_rgb(0xff, 0xb3, 0x00);
pub const NOTE: Color32 = Color32::from_rgb(0x9f, 0xd9, 0x8b);
pub const PLAYHEAD: Color32 = Color32::from_rgb(0x7d, 0xe0, 0x6a);
pub const RECORD: Color32 = Color32::from_rgb(0xe5, 0x4b, 0x4b);
pub const LED_ON: Color32 = Color32::from_rgb(0x8c, 0xe0, 0x5a);
pub const LED_OFF: Color32 = Color32::from_rgb(0x4a, 0x52, 0x58);
/// Step buttons alternate colour every beat, so the beats are easy to count.
pub const STEP_OFF: [Color32; 2] = [
    Color32::from_rgb(0x2a, 0x2e, 0x36),
    Color32::from_rgb(0x34, 0x2c, 0x2e),
];
pub const WHITE_KEY: Color32 = Color32::from_rgb(0xe4, 0xe7, 0xea);
pub const BLACK_KEY: Color32 = Color32::from_rgb(0x1c, 0x1e, 0x23);

/// Lines between panels and around windows.
pub const EDGE: Color32 = Color32::from_rgb(0x1f, 0x22, 0x29);
const WIDGET: Color32 = Color32::from_rgb(0x1d, 0x20, 0x27);
const WIDGET_HOVER: Color32 = Color32::from_rgb(0x2a, 0x2e, 0x37);
const PANEL_ROUNDING: f32 = 8.0;
const WIDGET_ROUNDING: f32 = 5.0;

pub fn stroke(width: f32, colour: Color32) -> egui::Stroke {
    egui::Stroke::new(width, colour)
}

pub fn apply(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = PANEL;
    visuals.window_fill = WINDOW;
    visuals.extreme_bg_color = WELL;
    visuals.faint_bg_color = ROW_DARK;
    visuals.selection.bg_fill = Color32::from_rgb(0x8a, 0x5c, 0x00);
    visuals.selection.stroke = stroke(1.0, ACCENT);
    visuals.hyperlink_color = ACCENT;
    visuals.override_text_color = Some(TEXT);
    visuals.window_rounding = egui::Rounding::same(PANEL_ROUNDING);
    visuals.window_stroke = stroke(1.0, EDGE);
    visuals.widgets.noninteractive.bg_stroke = stroke(1.0, EDGE);
    visuals.widgets.inactive.bg_fill = WIDGET;
    visuals.widgets.inactive.weak_bg_fill = WIDGET;
    visuals.widgets.hovered.weak_bg_fill = WIDGET_HOVER;
    visuals.widgets.hovered.bg_fill = WIDGET_HOVER;
    for widget in [
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
    ] {
        widget.rounding = egui::Rounding::same(WIDGET_ROUNDING);
    }
    ctx.set_visuals(visuals);
}
