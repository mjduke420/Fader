//! Small custom widgets shared by the windows.

use crate::theme;
use eframe::egui::{self, vec2, Color32, Response, Sense, Ui};
use std::ops::RangeInclusive;

const KNOB_SIZE: f32 = 20.0;
/// Pixels of vertical drag for a knob's full travel.
const KNOB_TRAVEL: f32 = 120.0;

/// A rotary knob: drag up and down to change, double-click to reset.
pub fn knob(
    ui: &mut Ui,
    value: &mut f32,
    range: RangeInclusive<f32>,
    default: f32,
    tip: &str,
) -> Response {
    let (lo, hi) = (*range.start(), *range.end());
    let (rect, mut response) =
        ui.allocate_exact_size(vec2(KNOB_SIZE, KNOB_SIZE), Sense::click_and_drag());
    if response.dragged() {
        *value = (*value - response.drag_delta().y * (hi - lo) / KNOB_TRAVEL).clamp(lo, hi);
        response.mark_changed();
    }
    if response.double_clicked() {
        *value = default;
        response.mark_changed();
    }
    let t = ((*value - lo) / (hi - lo)).clamp(0.0, 1.0);
    let angle = (-135.0 + 270.0 * t).to_radians();
    let centre = rect.center();
    let radius = KNOB_SIZE / 2.0 - 1.0;
    let painter = ui.painter();
    painter.circle_filled(centre, radius, theme::WELL);
    painter.circle_stroke(centre, radius, theme::stroke(1.0, theme::TEXT_DIM));
    let tip_point = centre + vec2(angle.sin(), -angle.cos()) * (radius - 1.0);
    painter.line_segment([centre, tip_point], theme::stroke(2.0, theme::ACCENT));
    response.on_hover_text(format!("{tip}: {value:.2}"))
}

/// A vertical level meter; `level` is linear, 1.0 is full scale.
pub fn meter(ui: &mut Ui, level: f32, size: egui::Vec2) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 2.0, theme::WELL);
    // Show 60 dB of range so quiet signals still register.
    let db = 20.0 * level.max(1e-6).log10();
    let fill = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
    if fill > 0.0 {
        let mut bar = rect.shrink(1.0);
        bar.set_top(bar.bottom() - bar.height() * fill);
        let colour = if level >= 0.98 {
            theme::RECORD
        } else {
            theme::LED_ON
        };
        painter.rect_filled(bar, 1.0, colour);
    }
}

/// A small round on/off light that toggles when clicked.
pub fn led(ui: &mut Ui, on: &mut bool, tip: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(14.0, 20.0), Sense::click());
    if response.clicked() {
        *on = !*on;
    }
    let colour = if *on { theme::LED_ON } else { theme::LED_OFF };
    ui.painter().circle_filled(rect.center(), 5.0, colour);
    response.on_hover_text(tip)
}

/// Note names with MIDI note 60 as C5.
pub fn note_name(pitch: u8) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    format!("{}{}", NAMES[(pitch % 12) as usize], pitch / 12)
}

pub fn is_black_key(pitch: u8) -> bool {
    matches!(pitch % 12, 1 | 3 | 6 | 8 | 10)
}

/// A distinct, stable colour for each pattern.
pub fn pattern_colour(index: usize) -> Color32 {
    let hue = (index as f32 * 0.137 + 0.08).fract();
    egui::ecolor::Hsva::new(hue, 0.5, 0.72, 1.0).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_names_follow_fl_studio_octaves() {
        assert_eq!(note_name(60), "C5");
        assert_eq!(note_name(61), "C#5");
        assert_eq!(note_name(0), "C0");
        assert_eq!(note_name(127), "G10");
    }

    #[test]
    fn black_keys_are_the_five_sharps() {
        let black: Vec<u8> = (0..12).filter(|p| is_black_key(*p)).collect();
        assert_eq!(black, vec![1, 3, 6, 8, 10]);
    }
}
