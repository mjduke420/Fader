//! The channel settings window (sampler or synth controls) and the MIDI
//! window (connected devices and MIDI learn).

use crate::app::FaderApp;
use crate::{theme, widgets};
use eframe::egui::{self, RichText, Slider};
use fader_core::library::AUDIO_EXTENSIONS;
use fader_core::{
    AutoTarget, BassParams, Instrument, SamplerParams, SynthParams, Wave, BASS_MAX_DETUNE,
    BASS_MAX_ENV_OCTAVES, BASS_MAX_GLIDE, CUT_GROUPS, SAMPLER_MAX_ATTACK, SAMPLER_MAX_DECAY,
    SAMPLER_MAX_GLIDE, SAMPLER_MAX_RELEASE, SAMPLER_MAX_TUNE,
};
use fader_midi::Target;

/// The selected channel's settings as a docked panel.
pub fn channel_panel(app: &mut FaderApp, ui: &mut egui::Ui) {
    let mut browse = false;
    let mut automate = None;
    let mut problem = None;
    let selected = app.view.selected;
    let Some(channel) = app.project.channels.get_mut(app.view.selected) else {
        ui.label("No channel selected.");
        return;
    };
    ui.horizontal(|ui| {
        ui.label("Name");
        ui.text_edit_singleline(&mut channel.name);
    });
    ui.separator();
    match &mut channel.instrument {
        Instrument::Sampler(params) => browse = sampler(ui, params),
        Instrument::Synth(params) => synth(ui, params, selected, &mut automate),
        Instrument::Bass(params) => bass(ui, params),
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

/// Returns true when the user asked to browse for a sample.
fn sampler(ui: &mut egui::Ui, params: &mut SamplerParams) -> bool {
    let file = params
        .path
        .as_ref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "(no sample)".to_string());
    let mut browse = false;
    ui.horizontal(|ui| {
        ui.label("Sample");
        ui.label(RichText::new(file).color(theme::ACCENT));
        browse = ui.button("Browse…").clicked();
    });
    ui.horizontal(|ui| {
        ui.label("Root note");
        ui.add(egui::DragValue::new(&mut params.root).range(0..=127));
        ui.label(RichText::new(widgets::note_name(params.root)).color(theme::TEXT_DIM));
    });
    ui.checkbox(
        &mut params.one_shot,
        "One-shot (play to the end, ignore note length)",
    );
    sampler_shape(ui, params);
    ui.label(
        RichText::new("Double-click a sample in the browser to add it as a new channel.")
            .color(theme::TEXT_DIM)
            .small(),
    );
    browse
}

/// Tuning, where it starts, its envelope, cut group and mono glide.
fn sampler_shape(ui: &mut egui::Ui, p: &mut SamplerParams) {
    ui.separator();
    ui.label(
        RichText::new("PITCH & START")
            .color(theme::TEXT_DIM)
            .small(),
    );
    ui.add(
        Slider::new(&mut p.tune, -SAMPLER_MAX_TUNE..=SAMPLER_MAX_TUNE)
            .step_by(0.01)
            .suffix(" st")
            .text("Tune"),
    )
    .on_hover_text("Semitones up or down; double-click to type, e.g. to put an 808 in key");
    ui.add(Slider::new(&mut p.start, 0.0..=0.99).text("Start"))
        .on_hover_text("Skip into the sample");
    ui.checkbox(&mut p.reverse, "Reverse");
    ui.separator();
    ui.label(RichText::new("ENVELOPE").color(theme::TEXT_DIM).small());
    ui.add(
        Slider::new(&mut p.attack, 0.0..=SAMPLER_MAX_ATTACK)
            .logarithmic(true)
            .suffix(" s")
            .text("Attack"),
    );
    ui.add(
        Slider::new(&mut p.decay, 0.0..=SAMPLER_MAX_DECAY)
            .logarithmic(true)
            .suffix(" s")
            .text("Decay"),
    )
    .on_hover_text(
        "Fades the sound out over this time; 0 plays it whole. Shortens long 808s and crashes",
    );
    ui.add_enabled_ui(!p.one_shot, |ui| {
        seconds(ui, &mut p.release, SAMPLER_MAX_RELEASE, "Release");
    });
    ui.separator();
    ui.label(RichText::new("CUT & GLIDE").color(theme::TEXT_DIM).small());
    ui.horizontal(|ui| {
        ui.label("Cut group");
        let label = |g: u8| {
            if g == 0 {
                "None".to_string()
            } else {
                g.to_string()
            }
        };
        egui::ComboBox::from_id_salt("sampler-cut")
            .selected_text(label(p.cut))
            .width(60.0)
            .show_ui(ui, |ui| {
                for group in 0..=CUT_GROUPS {
                    ui.selectable_value(&mut p.cut, group, label(group));
                }
            });
    })
    .response
    .on_hover_text(
        "Channels in the same group stop each other: put the open and closed hats in one",
    );
    ui.checkbox(&mut p.mono, "Mono (each note stops the one before)");
    ui.add_enabled_ui(p.mono, |ui| {
        ui.add(
            Slider::new(&mut p.glide, 0.0..=SAMPLER_MAX_GLIDE)
                .suffix(" s")
                .text("Glide"),
        )
        .on_hover_text("Overlap two notes to slide between them, as an 808 does");
    });
}

fn seconds(ui: &mut egui::Ui, value: &mut f32, max: f32, label: &str) {
    ui.add(
        Slider::new(value, 0.001..=max)
            .logarithmic(true)
            .suffix(" s")
            .text(label),
    );
}

/// The bass synth: mono, with glide between overlapping notes.
fn bass(ui: &mut egui::Ui, p: &mut BassParams) {
    ui.horizontal(|ui| {
        ui.label("Wave");
        egui::ComboBox::from_id_salt("bass-wave")
            .selected_text(p.wave.label())
            .width(80.0)
            .show_ui(ui, |ui| {
                for wave in Wave::ALL {
                    ui.selectable_value(&mut p.wave, wave, wave.label());
                }
            });
        widgets::knob(ui, &mut p.sub, 0.0..=1.0, 0.6, "Sub");
        widgets::knob(ui, &mut p.reese, 0.0..=1.0, 0.0, "Reese");
    });
    ui.add(
        Slider::new(&mut p.detune, 0.0..=BASS_MAX_DETUNE)
            .suffix(" ct")
            .text("Reese detune"),
    );
    ui.separator();
    ui.label(RichText::new("FILTER").color(theme::TEXT_DIM).small());
    ui.add(
        Slider::new(&mut p.cutoff, 20.0..=8_000.0)
            .logarithmic(true)
            .suffix(" Hz")
            .text("Cutoff"),
    );
    ui.add(Slider::new(&mut p.resonance, 0.0..=1.0).text("Resonance"));
    ui.add(
        Slider::new(&mut p.env_amount, 0.0..=BASS_MAX_ENV_OCTAVES)
            .suffix(" oct")
            .text("Env amount"),
    );
    seconds(ui, &mut p.env_decay, 5.0, "Env decay");
    ui.add(Slider::new(&mut p.drive, 0.0..=1.0).text("Drive"));
    ui.separator();
    ui.label(RichText::new("AMP & GLIDE").color(theme::TEXT_DIM).small());
    seconds(ui, &mut p.attack, 5.0, "Attack");
    seconds(ui, &mut p.decay, 5.0, "Decay");
    ui.add(Slider::new(&mut p.sustain, 0.0..=1.0).text("Sustain"));
    seconds(ui, &mut p.release, 5.0, "Release");
    ui.add(
        Slider::new(&mut p.glide, 0.0..=BASS_MAX_GLIDE)
            .suffix(" s")
            .text("Glide"),
    )
    .on_hover_text("Overlap two notes to glide between them");
}

fn synth(
    ui: &mut egui::Ui,
    params: &mut SynthParams,
    channel: usize,
    automate: &mut Option<AutoTarget>,
) {
    for (index, osc) in params.osc.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.label(format!("Osc {}", index + 1));
            egui::ComboBox::from_id_salt(("wave", index))
                .selected_text(osc.wave.label())
                .width(80.0)
                .show_ui(ui, |ui| {
                    for wave in Wave::ALL {
                        ui.selectable_value(&mut osc.wave, wave, wave.label());
                    }
                });
            ui.add(
                egui::DragValue::new(&mut osc.coarse)
                    .range(-48..=48)
                    .suffix(" st"),
            )
            .on_hover_text("Semitones");
            ui.add(
                egui::DragValue::new(&mut osc.fine)
                    .range(-100.0..=100.0)
                    .suffix(" ct"),
            )
            .on_hover_text("Cents");
            widgets::knob(ui, &mut osc.level, 0.0..=1.0, 0.5, "Level");
        });
    }
    ui.separator();
    ui.add(
        Slider::new(&mut params.attack, 0.001..=5.0)
            .logarithmic(true)
            .suffix(" s")
            .text("Attack"),
    );
    ui.add(
        Slider::new(&mut params.decay, 0.001..=5.0)
            .logarithmic(true)
            .suffix(" s")
            .text("Decay"),
    );
    ui.add(Slider::new(&mut params.sustain, 0.0..=1.0).text("Sustain"));
    ui.add(
        Slider::new(&mut params.release, 0.001..=5.0)
            .logarithmic(true)
            .suffix(" s")
            .text("Release"),
    );
    ui.separator();
    let cutoff = ui.add(
        Slider::new(&mut params.cutoff, 40.0..=18_000.0)
            .logarithmic(true)
            .suffix(" Hz")
            .text("Cutoff"),
    );
    widgets::automate_menu(&cutoff, AutoTarget::SynthCutoff(channel), automate);
    let resonance = ui.add(Slider::new(&mut params.resonance, 0.0..=1.0).text("Resonance"));
    widgets::automate_menu(&resonance, AutoTarget::SynthResonance(channel), automate);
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
    if ui.add(egui::Button::new(label).selected(waiting)).clicked() {
        app.learn = if waiting { None } else { Some(target) };
    }
    if ui.button("Clear").clicked() {
        app.config.midi_map.unbind(target);
        app.save_config();
    }
}
