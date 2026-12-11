//! The browser's Plugins list: Fader's own instruments and effects. Click an
//! instrument to add it to the channel rack, or an effect to switch it on
//! for the mixer track selected in the mixer.

use crate::app::FaderApp;
use crate::theme;
use eframe::egui::{self, RichText};
use fader_core::{AmpFx, Channel};

/// The guitar amp's name in the interface.
pub const AMP_NAME: &str = "Forge Amp";

#[derive(Clone, Copy)]
pub enum Pick {
    Synth,
    Bass,
    /// The Forge Amp with the preset at this index of `AmpFx::presets`.
    Amp(usize),
    Crusher,
    Delay,
    Reverb,
    Eq,
    LowPass,
}

fn entry(ui: &mut egui::Ui, label: &str, tip: &str) -> bool {
    ui.add(egui::Label::new(label).sense(egui::Sense::click()))
        .on_hover_text(tip)
        .clicked()
}

/// Draws the list; returns what was clicked.
pub fn list(ui: &mut egui::Ui) -> Vec<Pick> {
    let mut picks = Vec::new();
    egui::CollapsingHeader::new(RichText::new("Plugins").color(theme::ACCENT))
        .id_salt("plugins")
        .show(ui, |ui| {
            ui.label(
                RichText::new("Instruments · click to add")
                    .color(theme::TEXT_DIM)
                    .small(),
            );
            if entry(
                ui,
                "Synth",
                "Add a three-oscillator synth to the channel rack",
            ) {
                picks.push(Pick::Synth);
            }
            if entry(
                ui,
                "Bass synth",
                "Add the mono bass synth (glide, sub, reese, drive)",
            ) {
                picks.push(Pick::Bass);
            }
            ui.label(
                RichText::new("Effects · click to put on the selected mixer track")
                    .color(theme::TEXT_DIM)
                    .small(),
            );
            egui::CollapsingHeader::new(AMP_NAME)
                .id_salt("plugins-amp")
                .show(ui, |ui| {
                    for (index, (preset, _)) in AmpFx::presets().iter().enumerate() {
                        let tip = format!("{AMP_NAME} guitar amp, {preset} preset");
                        if entry(ui, preset, &tip) {
                            picks.push(Pick::Amp(index));
                        }
                    }
                });
            for (pick, label, tip) in [
                (
                    Pick::Crusher,
                    "Bitcrusher",
                    "Fewer bits and a lower rate: lo-fi grit",
                ),
                (Pick::Delay, "Delay", "Tempo-synced echoes"),
                (Pick::Reverb, "Reverb", "Room and hall ambience"),
                (Pick::Eq, "Parametric EQ", "Five-band EQ"),
                (
                    Pick::LowPass,
                    "Low-pass filter",
                    "Cut the highs, with resonance",
                ),
            ] {
                if entry(ui, label, tip) {
                    picks.push(pick);
                }
            }
        });
    picks
}

/// Carries out a click in the Plugins list.
pub fn apply(app: &mut FaderApp, pick: Pick) {
    let added = |app: &mut FaderApp, channel: Channel| {
        app.view.selected = app.project.add_channel(channel);
        app.view.show_rack = true;
        app.view.show_channel = true;
    };
    match pick {
        Pick::Synth => return added(app, Channel::synth("Synth")),
        Pick::Bass => return added(app, Channel::bass("Bass")),
        _ => {}
    }
    let track = app.view.mixer_selected;
    let Some(mix) = app.project.mixer.get_mut(track) else {
        return;
    };
    let fx = &mut mix.fx;
    let name = match pick {
        Pick::Amp(index) => {
            let (preset, settings) = AmpFx::presets()
                .into_iter()
                .nth(index)
                .unwrap_or(("Crunch", AmpFx::default()));
            fx.amp = settings;
            format!("{AMP_NAME} ({preset})")
        }
        Pick::Crusher => {
            fx.crush.on = true;
            "Bitcrusher".into()
        }
        Pick::Delay => {
            fx.delay.on = true;
            "Delay".into()
        }
        Pick::Reverb => {
            fx.reverb.on = true;
            "Reverb".into()
        }
        Pick::Eq => {
            fx.eq.on = true;
            "Parametric EQ".into()
        }
        Pick::LowPass => {
            fx.filter.on = true;
            "Low-pass filter".into()
        }
        Pick::Synth | Pick::Bass => return,
    };
    let track_name = if track == 0 {
        "the master".to_string()
    } else {
        format!("insert {track}")
    };
    app.view.show_mixer = true;
    app.view.status = format!("{name} is on {track_name}. Its controls are in the mixer.");
}
