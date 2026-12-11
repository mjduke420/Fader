//! Small custom widgets shared by the windows.

use crate::theme;
use eframe::egui::{self, vec2, Color32, Response, Sense, Ui};
use fader_core::{AutoTarget, Project};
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

/// The colour at a place in the channel palette.
pub fn palette_colour(place: usize) -> Color32 {
    let [r, g, b] = fader_midi::channel_colour(place).rgb;
    Color32::from_rgb(r, g, b)
}

/// A rack channel's colour, the same one its pad shows on the controller.
pub fn channel_colour(project: &Project, channel: usize) -> Color32 {
    palette_colour(project.channel_colour(channel))
}

/// Gives a knob or switch a right-click menu with "Automate" in it.
pub fn automate_menu(response: &Response, target: AutoTarget, wanted: &mut Option<AutoTarget>) {
    response.context_menu(|ui| {
        let automate = ui
            .button("Automate")
            .on_hover_text("Put a curve for this control on the playlist");
        if automate.clicked() {
            *wanted = Some(target);
            ui.close_menu();
        }
    });
}

/// Fader caps are this tall; the rest of the fader's height is its travel.
const FADER_CAP_HEIGHT: f32 = 22.0;
const FADER_GROOVE_WIDTH: f32 = 6.0;

/// Where a fader ends up after a vertical drag of `delta_y` pixels over a
/// travel of `travel` pixels: up is louder, and it stops at the ends.
pub fn fader_drag(value: f32, delta_y: f32, range: &RangeInclusive<f32>, travel: f32) -> f32 {
    let (lo, hi) = (*range.start(), *range.end());
    (value - delta_y * (hi - lo) / travel.max(1.0)).clamp(lo, hi)
}

/// A mixing-desk fader as big as `size`: drag the cap up and down,
/// double-click to put it back at `default`. A line marks `unity`.
pub fn fader(
    ui: &mut Ui,
    value: &mut f32,
    range: RangeInclusive<f32>,
    default: f32,
    unity: f32,
    size: egui::Vec2,
) -> Response {
    let (rect, mut response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let travel = rect.height() - FADER_CAP_HEIGHT;
    if response.dragged() {
        *value = fader_drag(*value, response.drag_delta().y, &range, travel);
        response.mark_changed();
    }
    if response.double_clicked() {
        *value = default;
        response.mark_changed();
    }
    let (lo, hi) = (*range.start(), *range.end());
    let height_of = |v: f32| {
        let t = ((v - lo) / (hi - lo)).clamp(0.0, 1.0);
        rect.bottom() - FADER_CAP_HEIGHT / 2.0 - t * travel
    };
    let painter = ui.painter();
    let groove = egui::Rect::from_center_size(rect.center(), vec2(FADER_GROOVE_WIDTH, travel));
    painter.rect_filled(groove, FADER_GROOVE_WIDTH / 2.0, theme::WELL);
    let unity_y = height_of(unity);
    painter.hline(
        rect.x_range().shrink(4.0),
        unity_y,
        theme::stroke(1.0, theme::TEXT_DIM),
    );
    let cap_centre = egui::pos2(rect.center().x, height_of(*value));
    let cap = egui::Rect::from_center_size(cap_centre, vec2(rect.width() - 4.0, FADER_CAP_HEIGHT));
    let fill = if response.dragged() || response.hovered() {
        theme::TEXT
    } else {
        Color32::from_rgb(0xb8, 0xbd, 0xc6)
    };
    painter.rect_filled(cap, 4.0, fill);
    painter.hline(
        cap.x_range().shrink(3.0),
        cap.center().y,
        theme::stroke(2.0, theme::WELL),
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragging_a_fader_up_raises_it_and_it_stops_at_the_ends() {
        let range = 0.0..=1.25;
        let up = fader_drag(0.5, -100.0, &range, 200.0);
        assert!((up - 1.125).abs() < 1e-6);
        assert_eq!(fader_drag(0.5, 1_000.0, &range, 200.0), 0.0);
        assert_eq!(fader_drag(0.5, -1_000.0, &range, 200.0), 1.25);
        // A fader with no room to travel still moves sensibly.
        assert!(fader_drag(0.5, -1.0, &range, 0.0).is_finite());
    }
}
