//! Small custom widgets shared by the windows.

use crate::{gauges, theme};
use eframe::egui::emath::Numeric;
use eframe::egui::{self, vec2, Button, Color32, Response, Sense, Slider, Ui, WidgetText};
use fader_core::singing::{Scale, KEY_NAMES};
use fader_core::{AutoTarget, Project};
use std::ops::RangeInclusive;

const KNOB_SIZE: f32 = 22.0;

/// A small knob for a row of controls: drag up and down to change,
/// double-click to reset. One that goes below zero fills from its middle.
pub fn knob(
    ui: &mut Ui,
    value: &mut f32,
    range: RangeInclusive<f32>,
    default: f32,
    tip: &str,
) -> Response {
    let centred = *range.start() < 0.0;
    let colour = theme::TEXT;
    gauges::ring_knob(ui, value, range, default, centred, colour, KNOB_SIZE)
        .on_hover_text(format!("{tip}: {value:.2}"))
}

/// One of several choices, amber while it is the chosen one.
pub fn pick(ui: &mut Ui, chosen: bool, label: impl Into<WidgetText>) -> Response {
    let label = label.into();
    if chosen {
        ui.add(Button::new(label.color(theme::TEXT_ON)).fill(theme::ACCENT))
    } else {
        ui.add(Button::new(label))
    }
}

/// [`pick`] that sets `current` to `value`.
pub fn pick_value<T: PartialEq>(
    ui: &mut Ui,
    current: &mut T,
    value: T,
    label: impl Into<WidgetText>,
) -> Response {
    let mut response = pick(ui, *current == value, label);
    if response.clicked() && *current != value {
        *current = value;
        response.mark_changed();
    }
    response
}

/// [`pick`] that switches something on and off.
pub fn toggle(ui: &mut Ui, on: &mut bool, label: impl Into<WidgetText>) -> Response {
    let mut response = pick(ui, *on, label);
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response
}

/// "1 bar", "8 bars".
pub fn bars(count: u32) -> String {
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} bar{plural}")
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

/// A slider that stays put under the right button, which egui's own would
/// follow, so that a right-click can open a menu on it.
pub fn slider<'a, N: Numeric>(ui: &Ui, value: &'a mut N, range: RangeInclusive<N>) -> Slider<'a> {
    let held = ui.input(|i| i.pointer.secondary_down() || i.pointer.secondary_released());
    let range = range.start().to_f64()..=range.end().to_f64();
    let slider = Slider::from_get_set(range, move |new| {
        if let (Some(new), false) = (new, held) {
            *value = N::from_f64(new);
        }
        value.to_f64()
    });
    if N::INTEGRAL {
        slider.integer()
    } else {
        slider
    }
}

/// Adds a [`slider`] with the "Automate" menu on all of it.
pub fn automated(
    ui: &mut Ui,
    slider: Slider,
    target: AutoTarget,
    wanted: &mut Option<AutoTarget>,
) -> Response {
    let response = ui.add(slider);
    // egui's slider feels clicks on its number only, not on its track.
    let track = response
        .rect
        .with_max_x(response.rect.left() + ui.spacing().slider_width);
    let track = ui.interact(track, response.id.with("automate"), Sense::click());
    automate_menu(&track, target, wanted);
    automate_menu(&response, target, wanted);
    response
}

/// Where a fader ends up after a vertical drag of `delta_y` pixels over a
/// travel of `travel` pixels: up is louder, and it stops at the ends.
pub fn fader_drag(value: f32, delta_y: f32, range: &RangeInclusive<f32>, travel: f32) -> f32 {
    let (lo, hi) = (*range.start(), *range.end());
    (value - delta_y * (hi - lo) / travel.max(1.0)).clamp(lo, hi)
}

/// The song's key and scale, and the lock that keeps notes to them.
pub fn song_key(ui: &mut egui::Ui, project: &mut Project) {
    let scale_label = |scale| match scale {
        Scale::Chromatic => "No scale",
        other => other.label(),
    };
    let key = &mut project.key;
    egui::ComboBox::from_id_salt("song_key")
        .selected_text(KEY_NAMES[usize::from(key.root % 12)])
        .width(44.0)
        .show_ui(ui, |ui| {
            for (root, name) in (0u8..).zip(KEY_NAMES) {
                pick_value(ui, &mut key.root, root, name);
            }
        });
    egui::ComboBox::from_id_salt("song_scale")
        .selected_text(scale_label(key.scale))
        .width((ui.available_width() - 52.0).clamp(80.0, 124.0))
        .truncate()
        .show_ui(ui, |ui| {
            for scale in Scale::ALL {
                pick_value(ui, &mut key.scale, scale, scale_label(scale));
            }
        })
        .response
        .on_hover_text("The song's key. Its notes are the light rows in the piano roll");
    let has_key = key.scale != Scale::Chromatic;
    ui.add_enabled_ui(has_key, |ui| {
        toggle(ui, &mut project.key_lock, "Lock").on_hover_text(
            "Notes you paint, move or play on the keyboard stay in the key, and so does \
             the vocoder. Drums and sliced breaks are left alone",
        );
    });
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
