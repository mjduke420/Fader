//! The mixer: a master strip, the inserts (eight to start with, up to a
//! hundred), and the selected track's effects and output routing.

use crate::app::FaderApp;
use crate::{eq_editor, theme, widgets};
use eframe::egui::{self, vec2, Button, RichText, Slider};
use fader_core::{
    AmpFx, AutoTarget, TrackFx, AMP_GATE_MAX, AMP_GATE_OFF, AMP_LEVEL_MAX, AMP_LEVEL_MIN,
    AMP_TONE_RANGE, CRUSH_MAX_BITS, CRUSH_MAX_RATE, CRUSH_MIN_BITS, CRUSH_MIN_RATE,
    MAX_MIXER_TRACKS,
};

const FADER_HEIGHT: f32 = 110.0;
const STRIP_WIDTH: f32 = 46.0;
/// Room the Add button takes at the end of the row of inserts.
const ADD_WIDTH: f32 = 56.0;
/// The row of inserts is never narrower than this, however small the window.
const MIN_INSERTS_WIDTH: f32 = 200.0;
/// Width kept for the master strip, the effects panel and the window's edges.
const AROUND_INSERTS: f32 = 330.0;
const EQ_WINDOW_SIZE: [f32; 2] = [680.0, 400.0];
const EQ_WINDOW_MIN: [f32; 2] = [360.0, 240.0];
/// Height of the band buttons and settings under the EQ graph.
const EQ_ROWS_HEIGHT: f32 = 56.0;

/// How wide the row of inserts is: as wide as its tracks need, up to what
/// the screen has room for; past that it scrolls.
fn inserts_width(inserts: usize, spacing: f32, screen_width: f32) -> f32 {
    let wanted = inserts as f32 * (STRIP_WIDTH + spacing) + ADD_WIDTH;
    let room = (screen_width - AROUND_INSERTS).max(MIN_INSERTS_WIDTH);
    wanted.min(room)
}

/// The mixer as a docked panel: master, the inserts (scrolling sideways when
/// they do not fit) and the selected track's effects on the right.
pub fn panel(app: &mut FaderApp, ui: &mut egui::Ui) {
    let inserts = app.project.mixer.len().saturating_sub(1);
    let width = inserts_width(inserts, ui.spacing().item_spacing.x, ui.available_width());
    egui::ScrollArea::vertical()
        .id_salt("mixer_panel")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| strip(app, ui, 0));
                ui.separator();
                egui::ScrollArea::horizontal()
                    .id_salt("mixer_inserts")
                    .max_width(width)
                    .min_scrolled_width(width)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            for track in 1..app.project.mixer.len() {
                                ui.vertical(|ui| strip(app, ui, track));
                            }
                            add_track(app, ui);
                        });
                    });
                ui.separator();
                ui.vertical(|ui| effects(app, ui));
            });
        });
}

/// Windows the mixer opens over the docked panels.
pub fn windows(app: &mut FaderApp, ctx: &egui::Context) {
    eq_window(app, ctx);
}

/// The selected track's EQ in a window of its own, with a bigger graph.
fn eq_window(app: &mut FaderApp, ctx: &egui::Context) {
    let track = app.view.mixer_selected;
    let Some(settings) = app.project.mixer.get_mut(track) else {
        app.view.eq_popped = false;
        return;
    };
    if !app.view.eq_popped || !settings.fx.eq.on {
        app.view.eq_popped = false;
        return;
    }
    let mut open = true;
    egui::Window::new("Parametric EQ")
        .open(&mut open)
        .default_size(EQ_WINDOW_SIZE)
        .min_size(EQ_WINDOW_MIN)
        .resizable(true)
        .show(ctx, |ui| {
            ui.label(RichText::new(settings.name.as_str()).color(theme::TEXT_DIM));
            let room = ui.available_size();
            let graph = vec2(room.x, (room.y - EQ_ROWS_HEIGHT).max(120.0));
            ui.push_id(("eq_window", track), |ui| {
                eq_editor::show(ui, &mut settings.fx.eq, graph);
            });
        });
    app.view.eq_popped = open;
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

fn strip(app: &mut FaderApp, ui: &mut egui::Ui, track: usize) {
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
        widgets::meter(ui, peak, vec2(8.0, FADER_HEIGHT));
        ui.spacing_mut().slider_width = FADER_HEIGHT;
        let volume = ui
            .add(
                Slider::new(&mut settings.volume, 0.0..=1.25)
                    .vertical()
                    .show_value(false),
            )
            .on_hover_text(format!("Volume: {:.2}", settings.volume));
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

fn effects(app: &mut FaderApp, ui: &mut egui::Ui) {
    ui.set_width(210.0);
    output_picker(app, ui);
    let track = app.view.mixer_selected;
    let Some(settings) = app.project.mixer.get_mut(track) else {
        return;
    };
    ui.horizontal(|ui| {
        ui.label(RichText::new("EFFECTS").color(theme::TEXT_DIM).small());
        ui.add(egui::TextEdit::singleline(&mut settings.name).desired_width(110.0));
    });
    let TrackFx {
        amp,
        eq,
        filter,
        crush,
        delay,
        reverb,
    } = &mut settings.fx;
    amp_controls(ui, amp);
    let popped = &mut app.view.eq_popped;
    ui.horizontal(|ui| {
        ui.checkbox(&mut eq.on, "Parametric EQ");
        if eq.on {
            ui.toggle_value(popped, "Pop out")
                .on_hover_text("Open the EQ in a bigger window of its own");
        }
    });
    if *popped && eq.on {
        ui.label(RichText::new("Open in its own window.").color(theme::TEXT_DIM));
    } else {
        // Each track remembers its own chosen band.
        ui.push_id(("eq", track), |ui| {
            ui.add_enabled_ui(eq.on, |ui| eq_editor::show(ui, eq, eq_editor::SMALL));
        });
    }
    ui.checkbox(&mut crush.on, "Bitcrusher");
    ui.add_enabled_ui(crush.on, |ui| {
        ui.add(
            Slider::new(&mut crush.bits, CRUSH_MIN_BITS..=CRUSH_MAX_BITS)
                .fixed_decimals(1)
                .text("Bits"),
        );
        ui.add(
            Slider::new(&mut crush.rate, CRUSH_MIN_RATE..=CRUSH_MAX_RATE)
                .logarithmic(true)
                .fixed_decimals(0)
                .suffix(" Hz")
                .text("Rate"),
        );
        ui.add(Slider::new(&mut crush.mix, 0.0..=1.0).text("Mix"));
    });
    ui.checkbox(&mut filter.on, "Low-pass filter");
    ui.add_enabled_ui(filter.on, |ui| {
        ui.add(
            Slider::new(&mut filter.cutoff, 40.0..=18_000.0)
                .logarithmic(true)
                .suffix(" Hz")
                .text("Cutoff"),
        );
        ui.add(Slider::new(&mut filter.resonance, 0.0..=1.0).text("Resonance"));
    });
    ui.checkbox(&mut delay.on, "Delay");
    ui.add_enabled_ui(delay.on, |ui| {
        ui.add(
            Slider::new(&mut delay.steps, 1..=16)
                .suffix(" steps")
                .text("Time"),
        );
        ui.add(Slider::new(&mut delay.feedback, 0.0..=0.9).text("Feedback"));
        ui.add(Slider::new(&mut delay.mix, 0.0..=1.0).text("Mix"));
    });
    ui.checkbox(&mut reverb.on, "Reverb");
    ui.add_enabled_ui(reverb.on, |ui| {
        ui.add(Slider::new(&mut reverb.size, 0.0..=1.0).text("Size"));
        ui.add(Slider::new(&mut reverb.damp, 0.0..=1.0).text("Damping"));
        ui.add(Slider::new(&mut reverb.mix, 0.0..=1.0).text("Mix"));
    });
}

/// The guitar amp: gate, pedal, preamp, tone stack, power amp and cab.
fn amp_controls(ui: &mut egui::Ui, amp: &mut AmpFx) {
    ui.horizontal(|ui| {
        ui.checkbox(&mut amp.on, crate::plugins::AMP_NAME)
            .on_hover_text("Guitar amp: gate, pedal, preamp, tone stack, power amp and cabinet");
        egui::ComboBox::from_id_salt("amp-preset")
            .selected_text("Preset")
            .width(90.0)
            .show_ui(ui, |ui| {
                for (name, preset) in AmpFx::presets() {
                    if ui.selectable_label(false, name).clicked() {
                        *amp = preset;
                    }
                }
            });
    });
    ui.add_enabled_ui(amp.on, |ui| {
        ui.horizontal(|ui| {
            widgets::knob(ui, &mut amp.boost, 0.0..=1.0, 0.0, "Boost");
            widgets::knob(ui, &mut amp.gain, 0.0..=1.0, 0.5, "Gain");
            widgets::knob(ui, &mut amp.presence, 0.0..=1.0, 0.4, "Presence");
        });
        let tone = -AMP_TONE_RANGE..=AMP_TONE_RANGE;
        for (value, label) in [
            (&mut amp.bass, "Bass"),
            (&mut amp.mid, "Mid"),
            (&mut amp.treble, "Treble"),
        ] {
            ui.add(Slider::new(value, tone.clone()).suffix(" dB").text(label));
        }
        ui.add(
            Slider::new(&mut amp.gate, AMP_GATE_OFF..=AMP_GATE_MAX)
                .suffix(" dB")
                .text("Gate"),
        )
        .on_hover_text("Silences hiss below this level; all the way left is off");
        ui.add(
            Slider::new(&mut amp.level, AMP_LEVEL_MIN..=AMP_LEVEL_MAX)
                .suffix(" dB")
                .text("Level"),
        );
        ui.checkbox(&mut amp.cab, "4x12 cabinet");
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mixer_widens_with_its_tracks_until_the_screen_is_full() {
        let eight = inserts_width(8, 8.0, 1920.0);
        let twenty = inserts_width(20, 8.0, 1920.0);
        assert_eq!(eight, 8.0 * 54.0 + ADD_WIDTH);
        assert!(twenty > eight);
        assert_eq!(inserts_width(99, 8.0, 1920.0), 1920.0 - AROUND_INSERTS);
        assert_eq!(inserts_width(99, 8.0, 300.0), MIN_INSERTS_WIDTH);
    }
}
