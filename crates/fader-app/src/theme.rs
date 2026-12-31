//! The look of the interface: its colours, its typeface and its text sizes.
//! Everything drawn takes them from here.
//!
//! Three colours have one job each: amber is what is selected, red is
//! recording, green is sound. Channel colours are for the music itself.

use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, FontId, TextStyle};

pub const PANEL: Color32 = Color32::from_rgb(0x17, 0x18, 0x1a);
/// Side panels, bars and windows, a step above the panel.
pub const SURFACE: Color32 = Color32::from_rgb(0x1f, 0x21, 0x23);
/// Buttons and other things to press.
pub const RAISED: Color32 = Color32::from_rgb(0x2a, 0x2c, 0x2f);
const RAISED_HOVER: Color32 = Color32::from_rgb(0x38, 0x3b, 0x3f);
pub const WELL: Color32 = Color32::from_rgb(0x10, 0x11, 0x12);
pub const ROW_LIGHT: Color32 = Color32::from_rgb(0x20, 0x22, 0x24);
pub const ROW_DARK: Color32 = Color32::from_rgb(0x1a, 0x1b, 0x1d);
pub const GRID: Color32 = Color32::from_rgb(0x27, 0x29, 0x2b);
pub const GRID_STRONG: Color32 = Color32::from_rgb(0x0d, 0x0e, 0x0f);
/// Lines between panels and around windows.
pub const EDGE: Color32 = Color32::from_rgb(0x35, 0x38, 0x3b);

pub const TEXT: Color32 = Color32::from_rgb(0xe6, 0xe4, 0xdf);
pub const TEXT_DIM: Color32 = Color32::from_rgb(0xa0, 0xa1, 0x9f);
/// Text on amber, green or any other bright fill.
pub const TEXT_ON: Color32 = Color32::from_rgb(0x17, 0x18, 0x1a);

/// Selected or being edited.
pub const ACCENT: Color32 = Color32::from_rgb(0xf0, 0xa8, 0x18);
/// Behind selected text, which stays light.
const TEXT_SELECTION: Color32 = Color32::from_rgb(0x6b, 0x4a, 0x08);
/// Recording, or waiting to; also a level that is too loud, and faults.
pub const RECORD: Color32 = Color32::from_rgb(0xe2, 0x47, 0x3c);
/// Sound is here: meters, what is playing, and keys held down.
pub const SIGNAL: Color32 = Color32::from_rgb(0x7f, 0xc4, 0x6a);

pub const PLAYHEAD: Color32 = TEXT;
pub const LED_ON: Color32 = Color32::from_rgb(0xc9, 0xc7, 0xc2);
pub const LED_OFF: Color32 = Color32::from_rgb(0x43, 0x46, 0x4a);
/// Step buttons alternate shade every beat, so the beats are easy to count.
pub const STEP_OFF: [Color32; 2] = [
    Color32::from_rgb(0x2c, 0x2f, 0x32),
    Color32::from_rgb(0x39, 0x35, 0x33),
];
pub const WHITE_KEY: Color32 = Color32::from_rgb(0xd6, 0xd5, 0xd1);
pub const BLACK_KEY: Color32 = Color32::from_rgb(0x1c, 0x1d, 0x1f);

/// The four text sizes.
pub const SMALL: f32 = 12.0;
pub const BODY: f32 = 13.0;
pub const LARGE: f32 = 15.0;
pub const TITLE: f32 = 22.0;

/// The one corner radius.
pub const ROUNDING: f32 = 2.0;

pub fn stroke(width: f32, colour: Color32) -> egui::Stroke {
    egui::Stroke::new(width, colour)
}

pub fn font(size: f32) -> FontId {
    FontId::proportional(size)
}

/// Barlow for all text; egui's own fonts fill in the symbols it lacks.
fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let barlow = FontData::from_static(include_bytes!("../assets/fonts/Barlow-Medium.ttf"));
    fonts.font_data.insert("Barlow".into(), barlow);
    if let Some(family) = fonts.families.get_mut(&FontFamily::Proportional) {
        family.insert(0, "Barlow".into());
    }
    fonts
}

pub fn apply(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    ctx.style_mut(|style| {
        style.text_styles = [
            (TextStyle::Small, font(SMALL)),
            (TextStyle::Body, font(BODY)),
            (TextStyle::Button, font(BODY)),
            (TextStyle::Heading, font(TITLE)),
            (TextStyle::Monospace, FontId::monospace(SMALL)),
        ]
        .into();
        style.spacing.interact_size.y = 24.0;
        style.spacing.button_padding = egui::vec2(8.0, 3.0);
        style.spacing.item_spacing = egui::vec2(6.0, 5.0);
    });
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = PANEL;
    visuals.window_fill = SURFACE;
    visuals.extreme_bg_color = WELL;
    visuals.faint_bg_color = ROW_DARK;
    visuals.selection.bg_fill = TEXT_SELECTION;
    visuals.selection.stroke = stroke(1.0, ACCENT);
    visuals.hyperlink_color = TEXT;
    visuals.window_stroke = stroke(1.0, EDGE);
    visuals.window_shadow = egui::Shadow::NONE;
    visuals.popup_shadow = egui::Shadow::NONE;
    let rounding = egui::Rounding::same(ROUNDING);
    visuals.window_rounding = rounding;
    visuals.menu_rounding = rounding;
    let widgets = &mut visuals.widgets;
    widgets.noninteractive.bg_stroke = stroke(1.0, EDGE);
    for (widget, fill) in [
        (&mut widgets.noninteractive, SURFACE),
        (&mut widgets.inactive, RAISED),
        (&mut widgets.hovered, RAISED_HOVER),
        (&mut widgets.active, RAISED_HOVER),
        (&mut widgets.open, RAISED_HOVER),
    ] {
        widget.rounding = rounding;
        widget.fg_stroke = stroke(1.0, TEXT);
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.expansion = 0.0;
    }
    // Tick boxes and slider tracks, which would vanish into a panel.
    widgets.inactive.bg_fill = EDGE;
    widgets.hovered.bg_stroke = egui::Stroke::NONE;
    widgets.active.bg_stroke = egui::Stroke::NONE;
    ctx.set_visuals(visuals);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How far apart two colours are in brightness, as WCAG counts it.
    fn contrast(a: Color32, b: Color32) -> f32 {
        let light = |c: Color32| {
            let part = |v: u8| {
                let v = f32::from(v) / 255.0;
                if v <= 0.03928 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * part(c.r()) + 0.7152 * part(c.g()) + 0.0722 * part(c.b())
        };
        let (a, b) = (light(a) + 0.05, light(b) + 0.05);
        a.max(b) / a.min(b)
    }

    #[test]
    fn all_text_can_be_read_on_what_is_behind_it() {
        for behind in [PANEL, SURFACE, RAISED, WELL, ROW_LIGHT, TEXT_SELECTION] {
            assert!(contrast(TEXT, behind) >= 4.5, "text on {behind:?}");
        }
        for behind in [PANEL, SURFACE, RAISED, WELL, ROW_LIGHT] {
            assert!(contrast(TEXT_DIM, behind) >= 4.5, "dim on {behind:?}");
        }
        for behind in [ACCENT, SIGNAL] {
            assert!(contrast(TEXT_ON, behind) >= 4.5, "dark on {behind:?}");
        }
    }
}
