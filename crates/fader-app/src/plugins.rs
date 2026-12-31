//! The browser's Plugins list: Fader's own instruments and effects. Click an
//! instrument to add it to the channel rack, or an effect to switch it on
//! for the mixer track selected in the mixer.

use crate::app::FaderApp;
use crate::mixer_fx::FxKind;
use crate::plugin_rack::PluginRack;
use crate::theme;
use crate::workspace::Workspace;
use eframe::egui::{self, RichText};
use fader_core::{presets, AmpFx, Channel};

/// The guitar amp's name in the interface.
pub const AMP_NAME: &str = "Forge Amp";

#[derive(Clone, Copy)]
pub enum Pick {
    Synth,
    Bass,
    /// The bass synth or the synth, with a preset's sound.
    BassSound(&'static str),
    SynthSound(&'static str),
    /// A Fader Kit instrument, by its kit name, played by the sampler.
    Kit(&'static str),
    /// The Forge Amp with the preset at this index of `AmpFx::presets`.
    Amp(usize),
    Crusher,
    Saturator,
    Ott,
    Delay,
    Reverb,
    Eq,
    LowPass,
    Duck,
    Limiter,
    /// The voice strip, with this effect switched on.
    PitchCorrector,
    Vocoder,
    /// An installed plugin, by its place in the list of those found.
    Installed(usize),
    /// Look for installed plugins again.
    Look,
}

fn entry(ui: &mut egui::Ui, label: &str, tip: &str) -> bool {
    ui.add(egui::Label::new(label).sense(egui::Sense::click()))
        .on_hover_text(tip)
        .clicked()
}

/// The plugins installed on this computer.
fn installed(ui: &mut egui::Ui, rack: &PluginRack, picks: &mut Vec<Pick>) {
    ui.label(
        RichText::new("Installed plugins · click to add")
            .color(theme::TEXT_DIM)
            .small(),
    );
    if rack.looking() {
        ui.label("Looking for plugins…");
        return;
    }
    let instruments = rack.found.iter().enumerate().filter(|(_, f)| f.instrument);
    let mut none = true;
    for (index, plugin) in instruments {
        none = false;
        let tip = format!(
            "{} by {}, with {} ready-made sounds. Adds it to the channel rack",
            plugin.name,
            plugin.vendor,
            plugin.sounds.len()
        );
        if entry(ui, &plugin.name, &tip) {
            picks.push(Pick::Installed(index));
        }
    }
    if none {
        ui.label("None found. Fader plays CLAP instruments.");
    }
    for problem in &rack.problems {
        ui.label(RichText::new(problem).color(theme::RECORD).small());
    }
    let look = ui.small_button("Look again");
    let folders: Vec<String> = fader_plugin::scan::folders()
        .iter()
        .map(|f| f.display().to_string())
        .collect();
    if look
        .on_hover_text(format!("Looks in {}", folders.join(", ")))
        .clicked()
    {
        picks.push(Pick::Look);
    }
}

/// Draws the list; returns what was clicked.
pub fn list(ui: &mut egui::Ui, rack: &PluginRack) -> Vec<Pick> {
    let mut picks = Vec::new();
    egui::CollapsingHeader::new("Instruments and effects")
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
            for (preset, label, tip) in BASS_SOUNDS {
                if entry(ui, label, tip) {
                    picks.push(Pick::BassSound(preset));
                }
            }
            if entry(
                ui,
                "Supersaw",
                "The synth with seven wide, detuned voices: big EDM chords and leads",
            ) {
                picks.push(Pick::SynthSound("Supersaw"));
            }
            for (kit_name, label, tip) in KIT_INSTRUMENTS {
                if entry(ui, label, tip) {
                    picks.push(Pick::Kit(kit_name));
                }
            }
            installed(ui, rack, &mut picks);
            ui.label(
                RichText::new("Voice · click to sing through")
                    .color(theme::TEXT_DIM)
                    .small(),
            );
            for (pick, label, tip) in [
                (
                    Pick::PitchCorrector,
                    "Pitch corrector",
                    "Turns the microphone on and pulls your singing onto the note",
                ),
                (
                    Pick::Vocoder,
                    "Vocoder",
                    "Turns the microphone on; hold keys and sing to play your voice",
                ),
            ] {
                if entry(ui, label, tip) {
                    picks.push(pick);
                }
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
                (
                    Pick::Saturator,
                    "Saturator",
                    "Warm, hard or folding drive, for weight and bite",
                ),
                (
                    Pick::Ott,
                    "OTT",
                    "Three-band squash, up and down: dense, bright EDM and dubstep sounds",
                ),
                (Pick::Delay, "Delay", "Tempo-synced echoes"),
                (Pick::Reverb, "Reverb", "Room and hall ambience"),
                (Pick::Eq, "Parametric EQ", "Five-band EQ"),
                (
                    Pick::LowPass,
                    "Filter",
                    "Low-pass, high-pass, band-pass or notch, with resonance",
                ),
                (
                    Pick::Duck,
                    "Ducker",
                    "Dips the track each time the kick plays: the pumping side-chain sound",
                ),
                (
                    Pick::Limiter,
                    "Limiter",
                    "Holds peaks under a ceiling; turn its gain up for loudness",
                ),
            ] {
                if entry(ui, label, tip) {
                    picks.push(pick);
                }
            }
        });
    picks
}

/// Bass synth sounds offered in the Plugins list: preset, label, tip.
const BASS_SOUNDS: [(&str, &str, &str); 3] = [
    (
        "808",
        "808 bass",
        "A booming sine with a punch at the front; overlap notes to slide",
    ),
    (
        "Reese",
        "Reese bass",
        "Wide, slowly moving detuned saws, for drum and bass",
    ),
    (
        "Wobble",
        "Wobble bass",
        "The filter opens and shuts in time; automate LFO 1 speed to change it",
    ),
];

/// Fader Kit instruments offered in the Plugins list: kit name, label, tip.
const KIT_INSTRUMENTS: [(&str, &str, &str); 3] = [
    (
        "Choir",
        "Choir",
        "Six voices singing \"aah\", with vibrato and breath",
    ),
    (
        "Horns",
        "Horns",
        "A brass section that scoops into each note",
    ),
    (
        "80s Bass",
        "80s bass",
        "Detuned saws through a snappy resonant filter",
    ),
];

/// A sampler channel playing a Fader Kit instrument, writing the kit's
/// sounds first if this one is missing.
fn kit_channel(kit_name: &str) -> Result<Channel, String> {
    let library = crate::config::home_library().ok_or("no home folder for the sample library")?;
    let sound = fader_engine::kit::sound(kit_name).ok_or("that instrument is not in the kit")?;
    let path = sound.path_in(&library);
    if !path.is_file() {
        crate::config::install_kit()?;
    }
    Ok(crate::app::sampler_for(kit_name, &path))
}

/// The first channel named like a kick, for a new ducker to follow.
fn kick_channel(project: &fader_core::Project) -> Option<usize> {
    project
        .channels
        .iter()
        .position(|c| c.name.to_lowercase().contains("kick"))
}

/// Opens the voice strip, and the microphone with it, unless it is open.
fn open_voice(app: &mut FaderApp) {
    app.go(Workspace::Record);
    if app.voice.is_none() {
        app.toggle_voice();
    }
}

/// Carries out a click in the Plugins list.
pub fn apply(app: &mut FaderApp, pick: Pick) {
    let added = |app: &mut FaderApp, channel: Channel| {
        app.view.selected = app.project.add_channel(channel);
        app.go(Workspace::Write);
    };
    match pick {
        Pick::Synth => return added(app, Channel::synth("Synth")),
        Pick::Bass => return added(app, Channel::bass("Bass")),
        Pick::BassSound(preset) => {
            if let Some(channel) = presets::bass_channel(preset) {
                added(app, channel);
            }
            return;
        }
        Pick::SynthSound(preset) => {
            if let Some(channel) = presets::synth_channel(preset) {
                added(app, channel);
            }
            return;
        }
        Pick::Kit(kit_name) => {
            match kit_channel(kit_name) {
                Ok(channel) => added(app, channel),
                Err(e) => app.view.status = e,
            }
            return;
        }
        Pick::Installed(index) => {
            if let Some(plugin) = app.plugins.found.get(index) {
                let channel = Channel::plugin(&plugin.name, &plugin.id, &plugin.name);
                added(app, channel);
                // Gives the plugin its number in the project.
                app.project.sanitize();
            }
            return;
        }
        Pick::Look => return app.plugins.look(),
        Pick::PitchCorrector => {
            app.project.voice.tune.on = true;
            return open_voice(app);
        }
        Pick::Vocoder => {
            app.project.voice.vocoder.on = true;
            return open_voice(app);
        }
        _ => {}
    }
    let track = app.view.mixer_selected;
    let kick = kick_channel(&app.project);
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
        Pick::Saturator => {
            fx.saturate.on = true;
            "Saturator".into()
        }
        Pick::Ott => {
            fx.ott.on = true;
            "OTT".into()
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
            "Filter".into()
        }
        Pick::Duck => {
            fx.duck.on = true;
            fx.duck.source = fx.duck.source.or(kick);
            match fx.duck.source {
                Some(_) => "Ducker (following the kick)".into(),
                None => "Ducker (on every beat)".into(),
            }
        }
        Pick::Limiter => {
            fx.limiter.on = true;
            "Limiter".into()
        }
        Pick::Synth
        | Pick::Bass
        | Pick::BassSound(_)
        | Pick::SynthSound(_)
        | Pick::Kit(_)
        | Pick::PitchCorrector
        | Pick::Vocoder
        | Pick::Installed(_)
        | Pick::Look => return,
    };
    let track_name = if track == 0 {
        "the master".to_string()
    } else {
        format!("insert {track}")
    };
    app.view.fx = match pick {
        Pick::Amp(_) => FxKind::Amp,
        Pick::Crusher => FxKind::Crush,
        Pick::Saturator => FxKind::Saturate,
        Pick::Ott => FxKind::Ott,
        Pick::Delay => FxKind::Delay,
        Pick::Reverb => FxKind::Reverb,
        Pick::LowPass => FxKind::Filter,
        Pick::Duck => FxKind::Duck,
        _ => FxKind::Limiter,
    };
    app.go(Workspace::Mix);
    app.view.status = format!("{name} is on {track_name}.");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_ducker_follows_the_channel_named_kick() {
        let mut project = fader_core::Project::new();
        assert_eq!(kick_channel(&project), None);
        for name in ["Hats", "Big Kick 2", "Kick"] {
            project.add_channel(Channel::sampler(name, None));
        }
        assert_eq!(kick_channel(&project), Some(1));
    }
}
