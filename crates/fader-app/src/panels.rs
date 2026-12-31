//! The channel settings window (sampler or synth controls) and the MIDI
//! window (connected devices and MIDI learn).

use crate::app::FaderApp;
use crate::{instruments, theme};
use eframe::egui::{self, RichText};
use fader_core::library::AUDIO_EXTENSIONS;
use fader_core::Instrument;
use fader_midi::Target;

/// The selected channel's settings as a docked panel.
pub fn channel_panel(app: &mut FaderApp, ui: &mut egui::Ui) {
    let mut browse = false;
    let mut automate = None;
    let mut problem = None;
    let (selected, bpm) = (app.view.selected, app.project.bpm);
    let Some(channel) = app.project.channels.get_mut(app.view.selected) else {
        ui.label("No channel selected.");
        return;
    };
    let name = egui::TextEdit::singleline(&mut channel.name)
        .font(crate::theme::font(crate::theme::LARGE))
        .desired_width(f32::INFINITY);
    ui.add(name).on_hover_text("The channel's name");
    ui.add_space(4.0);
    instruments::arp(ui, &mut channel.arp);
    ui.separator();
    match &mut channel.instrument {
        Instrument::Sampler(params) => {
            browse = instruments::sampler(ui, params, selected, bpm, &mut automate);
        }
        Instrument::Synth(params) => instruments::synth(ui, params, selected, &mut automate),
        Instrument::Bass(params) => instruments::bass(ui, params, selected, &mut automate),
        Instrument::Plugin(params) => {
            problem = crate::plugin_panel::show(ui, params, &mut app.plugins);
        }
    }
    if let Some(problem) = problem {
        app.view.status = problem;
    }
    if let Some(target) = automate {
        app.automate(target);
    }
    if browse {
        let dialog = rfd::FileDialog::new().add_filter("Audio", &AUDIO_EXTENSIONS);
        if let Some(path) = dialog.pick_file() {
            app.load_into_selected(&path);
        }
    }
}

fn learn_targets() -> Vec<Target> {
    let mut targets = vec![
        Target::TogglePlay,
        Target::ToggleRecord,
        Target::RecordVoice,
        Target::ToggleVocoder,
        Target::PrevChannel,
        Target::NextChannel,
        Target::Tempo,
        Target::MasterVolume,
        Target::SelectedVolume,
        Target::SelectedPan,
        Target::SelectedCutoff,
        Target::SelectedResonance,
    ];
    targets.extend((1..fader_core::MIXER_TRACKS).map(Target::MixerVolume));
    targets
}

/// The FLkey's pads as they are lit, in a window of their own.
pub fn flkey_pads(app: &mut FaderApp, ctx: &egui::Context) {
    let mut open = app.view.show_flkey;
    egui::Window::new("FLkey pads")
        .open(&mut open)
        .default_pos([1_000.0, 120.0])
        .resizable(false)
        .show(ctx, |ui| {
            ui.set_width(320.0);
            crate::flkey::panel(app, ui);
        });
    app.view.show_flkey = open;
}

pub fn midi_settings(app: &mut FaderApp, ctx: &egui::Context) {
    let mut open = app.view.show_midi;
    egui::Window::new("MIDI")
        .open(&mut open)
        .default_pos([900.0, 100.0])
        .resizable(false)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("DEVICES").color(theme::TEXT_DIM).small());
                if ui.button("Rescan").clicked() {
                    app.connect_midi();
                }
            });
            if app.midi.ports.is_empty() {
                ui.label("No MIDI devices found. Plug one in and press Rescan.");
            }
            for port in &app.midi.ports {
                ui.label(format!("• {port}"));
            }
            for error in &app.midi.errors {
                ui.label(RichText::new(error).color(theme::RECORD));
            }
            ui.label(
                RichText::new(
                    "Keys play the selected channel. Shift + pads 1 to 3 pick what the pads do.",
                )
                .color(theme::TEXT_DIM)
                .small(),
            );
            flkey_section(app, ui);
            ui.separator();
            ui.label(
                RichText::new("CONTROLS · press Learn, then move a knob or press a button")
                    .color(theme::TEXT_DIM)
                    .small(),
            );
            egui::Grid::new("midi_learn")
                .num_columns(4)
                .striped(true)
                .show(ui, |ui| {
                    for target in learn_targets() {
                        learn_row(app, ui, target);
                        ui.end_row();
                    }
                });
        });
    app.view.show_midi = open;
}

/// The FLkey DAW-mode switch and a monitor of the latest MIDI messages.
fn flkey_section(app: &mut FaderApp, ui: &mut egui::Ui) {
    let mut daw_mode = app.config.flkey_daw_mode;
    ui.checkbox(
        &mut daw_mode,
        "FLkey DAW mode (Shift, pads and transport buttons)",
    );
    if daw_mode != app.config.flkey_daw_mode {
        app.config.flkey_daw_mode = daw_mode;
        app.save_config();
        app.connect_midi();
    }
    let link = match &app.daw_link {
        Some(link) => format!("DAW port open: {}", link.port),
        None if daw_mode => "No FLkey DAW port found.".to_string(),
        None => "DAW mode is off.".to_string(),
    };
    ui.label(RichText::new(link).color(theme::TEXT_DIM).small());
    ui.label(
        RichText::new("LAST MESSAGES")
            .color(theme::TEXT_DIM)
            .small(),
    );
    for line in &app.monitor {
        ui.label(RichText::new(line).monospace().small());
    }
}

fn learn_row(app: &mut FaderApp, ui: &mut egui::Ui, target: Target) {
    ui.label(target.label());
    match app.config.midi_map.source_of(target) {
        Some(source) => ui.label(format!("CC {} · ch {}", source.cc, source.channel + 1)),
        None => ui.label(RichText::new("not set").color(theme::TEXT_DIM)),
    };
    let waiting = app.learn == Some(target);
    let label = if waiting {
        "Move a control…"
    } else {
        "Learn"
    };
    if crate::widgets::pick(ui, waiting, label).clicked() {
        app.learn = if waiting { None } else { Some(target) };
    }
    if ui.button("Clear").clicked() {
        app.config.midi_map.unbind(target);
        app.save_config();
    }
}
