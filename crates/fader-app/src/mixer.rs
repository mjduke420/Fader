//! The mixer: a master strip, the inserts (eight to start with, up to a
//! hundred), and the selected track's output and effects. The faders fill
//! the mixer's height; each effect is one line that opens its controls in a
//! window (see `mixer_fx`).

use crate::app::FaderApp;
use crate::{mixer_fx, theme, widgets};
use eframe::egui::{self, vec2, Button, RichText};
use fader_core::{AutoTarget, MixTrack, MAX_MIXER_TRACKS};

const STRIP_WIDTH: f32 = 72.0;
const FADER_WIDTH: f32 = 40.0;
const METER_WIDTH: f32 = 10.0;
/// Height of a strip's name button and its pan and mute row, with spacing;
/// the fader gets the rest of the mixer's height.
const STRIP_CHROME: f32 = 70.0;
const MIN_FADER_HEIGHT: f32 = 80.0;
/// Fader positions: unity gain is marked on the travel.
const VOLUME_MAX: f32 = 1.25;
const UNITY: f32 = 1.0;
/// Room the Add button takes at the end of the row of inserts.
const ADD_WIDTH: f32 = 56.0;
const EFFECTS_WIDTH: f32 = 240.0;
/// Width a separator takes between the mixer's three parts.
const SEPARATOR_WIDTH: f32 = 14.0;

/// How many insert strips fit in `room` beside the Add button.
fn inserts_that_fit(room: f32, spacing: f32) -> usize {
    ((room - ADD_WIDTH) / (STRIP_WIDTH + spacing)).max(0.0) as usize
}

/// Adds inserts until the mixer has at least `wanted` (and no more than the
/// limit), so the row of strips fills the panel. Never removes any.
fn fill_inserts(app: &mut FaderApp, wanted: usize) {
    while app.project.mixer.len() - 1 < wanted && app.project.add_mixer_track().is_some() {}
}

/// The mixer as a docked panel: master on the left, the selected track's
/// effects against the right edge, and insert strips filling the space
/// between (scrolling sideways past what fits).
pub fn panel(app: &mut FaderApp, ui: &mut egui::Ui) {
    let spacing = ui.spacing().item_spacing.x;
    // Leave room for the inserts' sideways scroll bar.
    let scroll_bar = ui.spacing().scroll.bar_width + ui.spacing().item_spacing.y;
    let fader_height = (ui.available_height() - STRIP_CHROME - scroll_bar).max(MIN_FADER_HEIGHT);
    let room =
        ui.available_width() - STRIP_WIDTH - EFFECTS_WIDTH - 2.0 * SEPARATOR_WIDTH - 4.0 * spacing;
    let room = room.max(ADD_WIDTH);
    fill_inserts(app, inserts_that_fit(room, spacing));
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| strip(app, ui, 0, fader_height));
        ui.separator();
        egui::ScrollArea::horizontal()
            .id_salt("mixer_inserts")
            .max_width(room)
            .min_scrolled_width(room)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    for track in 1..app.project.mixer.len() {
                        ui.vertical(|ui| strip(app, ui, track, fader_height));
                    }
                    add_track(app, ui);
                });
            });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            ui.vertical(|ui| effects(app, ui));
            ui.separator();
        });
    });
}

/// Windows the mixer opens over the docked panels: one per open effect.
pub fn windows(app: &mut FaderApp, ctx: &egui::Context) {
    mixer_fx::windows(app, ctx);
}

fn add_track(app: &mut FaderApp, ui: &mut egui::Ui) {
    let inserts = app.project.mixer.len() - 1;
    let room = app.project.mixer.len() < MAX_MIXER_TRACKS;
    let hint = format!("{inserts} of {} inserts", MAX_MIXER_TRACKS - 1);
    let add = ui
        .add_enabled(room, Button::new("+ Add"))
        .on_hover_text(hint)
        .on_disabled_hover_text("The mixer is full");
    if add.clicked() {
        if let Some(track) = app.project.add_mixer_track() {
            app.view.mixer_selected = track;
        }
    }
}

/// Where a track's sound goes: the master or another insert.
fn output_picker(app: &mut FaderApp, ui: &mut egui::Ui) {
    let track = app.view.mixer_selected;
    if track == 0 {
        ui.label(RichText::new("The master plays to the speakers.").color(theme::TEXT_DIM));
        return;
    }
    let Some(current) = app.project.mixer.get(track).map(|t| t.output) else {
        return;
    };
    let name = |index: usize| app.project.mixer[index].name.clone();
    let mut chosen = current;
    ui.horizontal(|ui| {
        ui.label("Output");
        egui::ComboBox::from_id_salt("mixer_output")
            .selected_text(name(current))
            .width(130.0)
            .show_ui(ui, |ui| {
                for target in 0..app.project.mixer.len() {
                    if app.project.can_route(track, target) {
                        ui.selectable_value(&mut chosen, target, name(target));
                    }
                }
            });
    })
    .response
    .on_hover_text("Play this track into another one to share its effects");
    if chosen != current {
        app.project.route_track(track, chosen);
    }
}

fn strip(app: &mut FaderApp, ui: &mut egui::Ui, track: usize, fader_height: f32) {
    ui.set_width(STRIP_WIDTH);
    let peak = app.peaks.get(track).copied().unwrap_or(0.0);
    let output = app.project.mixer.get(track).map_or(0, |t| t.output);
    let plays_into = app
        .project
        .mixer
        .get(output)
        .map(|t| format!("Plays into {}", t.name))
        .unwrap_or_default();
    let selected = app.view.mixer_selected == track;
    let mut automate = None;
    let Some(settings) = app.project.mixer.get_mut(track) else {
        return;
    };
    let name = Button::new(RichText::new(settings.name.as_str()).small())
        .selected(selected)
        .truncate();
    let name = ui.add_sized([STRIP_WIDTH, 18.0], name);
    let name = if track == 0 {
        name
    } else {
        name.on_hover_text(plays_into)
    };
    if name.clicked() {
        app.view.mixer_selected = track;
    }
    ui.horizontal(|ui| {
        widgets::meter(ui, peak, vec2(METER_WIDTH, fader_height));
        let default = MixTrack::new("").volume;
        let volume = widgets::fader(
            ui,
            &mut settings.volume,
            0.0..=VOLUME_MAX,
            default,
            UNITY,
            vec2(FADER_WIDTH, fader_height),
        )
        .on_hover_text(format!(
            "Volume: {:.2} · double-click to reset",
            settings.volume
        ));
        widgets::automate_menu(&volume, AutoTarget::MixerVolume(track), &mut automate);
    });
    ui.horizontal(|ui| {
        let pan = widgets::knob(ui, &mut settings.pan, -1.0..=1.0, 0.0, "Pan");
        widgets::automate_menu(&pan, AutoTarget::MixerPan(track), &mut automate);
        let mut on = !settings.mute;
        let led = widgets::led(ui, &mut on, "Mute");
        widgets::automate_menu(&led, AutoTarget::MixerOn(track), &mut automate);
        settings.mute = !on;
    });
    if let Some(target) = automate {
        app.automate(target);
    }
}

/// The selected track: its name, where it plays to and its effects.
fn effects(app: &mut FaderApp, ui: &mut egui::Ui) {
    ui.set_width(EFFECTS_WIDTH);
    let track = app.view.mixer_selected;
    if let Some(settings) = app.project.mixer.get_mut(track) {
        ui.add(egui::TextEdit::singleline(&mut settings.name).desired_width(EFFECTS_WIDTH));
    }
    output_picker(app, ui);
    ui.label(RichText::new("EFFECTS").color(theme::TEXT_DIM).small());
    mixer_fx::list(app, ui);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_inserts_fill_the_room_left_between_master_and_effects() {
        let spacing = 8.0;
        let strip = STRIP_WIDTH + spacing;
        assert_eq!(inserts_that_fit(ADD_WIDTH + strip * 12.0, spacing), 12);
        assert_eq!(inserts_that_fit(ADD_WIDTH + strip * 12.5, spacing), 12);
        assert_eq!(inserts_that_fit(10.0, spacing), 0);
    }
}
