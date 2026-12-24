//! Ready-made sounds for Fader's own synths, by name. The first of each is
//! the sound a new channel starts with.

use crate::model::*;
use crate::modulation::*;

/// A place in [`LFO_DIVISIONS`].
const EIGHTH: u8 = 8;

pub fn bass_presets() -> Vec<(&'static str, BassParams)> {
    let plain = BassParams::default;
    vec![
        ("Classic", plain()),
        (
            "808",
            BassParams {
                wave: Wave::Sine,
                sub: 0.0,
                cutoff: 6_000.0,
                resonance: 0.0,
                env_amount: 0.0,
                drive: 0.35,
                glide: 0.09,
                attack: 0.001,
                decay: 0.9,
                sustain: 0.0,
                release: 0.12,
                mods: Mods {
                    pitch_env: PitchEnv {
                        amount: 24.0,
                        time: 0.07,
                    },
                    ..Mods::default()
                },
                ..plain()
            },
        ),
        (
            "Reese",
            BassParams {
                sub: 0.7,
                reese: 1.0,
                detune: 22.0,
                cutoff: 420.0,
                resonance: 0.15,
                env_amount: 0.0,
                drive: 0.4,
                sustain: 1.0,
                release: 0.15,
                mods: Mods {
                    lfo1: Lfo {
                        depth: 0.18,
                        division: 1,
                        ..Lfo::default()
                    },
                    ..Mods::default()
                },
                unison: Unison {
                    voices: 3,
                    detune: 14.0,
                    spread: 0.6,
                },
                ..plain()
            },
        ),
        (
            "Wobble",
            BassParams {
                sub: 0.8,
                reese: 0.5,
                cutoff: 520.0,
                resonance: 0.55,
                env_amount: 0.0,
                drive: 0.6,
                sustain: 1.0,
                mods: Mods {
                    lfo1: Lfo {
                        depth: 0.6,
                        division: EIGHTH,
                        ..Lfo::default()
                    },
                    ..Mods::default()
                },
                ..plain()
            },
        ),
        (
            "Acid",
            BassParams {
                sub: 0.0,
                cutoff: 260.0,
                resonance: 0.85,
                env_amount: 4.0,
                env_decay: 0.18,
                drive: 0.5,
                sustain: 0.6,
                glide: 0.05,
                ..plain()
            },
        ),
    ]
}

pub fn synth_presets() -> Vec<(&'static str, SynthParams)> {
    let osc = |wave, coarse, fine, level| Osc {
        wave,
        coarse,
        fine,
        level,
    };
    vec![
        ("Classic", SynthParams::default()),
        (
            "Supersaw",
            SynthParams {
                osc: [
                    osc(Wave::Saw, 0, 0.0, 0.8),
                    osc(Wave::Saw, 12, 0.0, 0.35),
                    osc(Wave::Saw, -12, 0.0, 0.3),
                ],
                attack: 0.005,
                decay: 0.4,
                sustain: 0.8,
                release: 0.35,
                cutoff: 9_000.0,
                resonance: 0.1,
                unison: Unison {
                    voices: 7,
                    detune: 24.0,
                    spread: 0.9,
                },
                ..SynthParams::default()
            },
        ),
        (
            "Pluck",
            SynthParams {
                osc: [
                    osc(Wave::Saw, 0, 0.0, 0.8),
                    osc(Wave::Square, 0, 6.0, 0.4),
                    osc(Wave::Sine, -12, 0.0, 0.4),
                ],
                attack: 0.001,
                decay: 0.12,
                sustain: 0.0,
                release: 0.1,
                cutoff: 3_200.0,
                resonance: 0.3,
                unison: Unison {
                    voices: 3,
                    detune: 12.0,
                    spread: 0.6,
                },
                ..SynthParams::default()
            },
        ),
        (
            "Soft pad",
            SynthParams {
                osc: [
                    osc(Wave::Saw, 0, 0.0, 0.6),
                    osc(Wave::Triangle, 12, 5.0, 0.4),
                    osc(Wave::Saw, -12, -5.0, 0.4),
                ],
                attack: 0.6,
                decay: 1.0,
                sustain: 0.8,
                release: 1.2,
                cutoff: 1_400.0,
                resonance: 0.1,
                unison: Unison {
                    voices: 5,
                    detune: 16.0,
                    spread: 1.0,
                },
                mods: Mods {
                    lfo1: Lfo {
                        depth: 0.12,
                        division: 0,
                        ..Lfo::default()
                    },
                    ..Mods::default()
                },
                ..SynthParams::default()
            },
        ),
        (
            "Gated",
            SynthParams {
                sustain: 1.0,
                cutoff: 6_000.0,
                unison: Unison {
                    voices: 5,
                    ..Unison::default()
                },
                mods: Mods {
                    lfo1: Lfo {
                        shape: LfoShape::Square,
                        target: LfoTarget::Volume,
                        depth: 1.0,
                        division: 10,
                        ..Lfo::default()
                    },
                    ..Mods::default()
                },
                ..SynthParams::default()
            },
        ),
    ]
}

/// A bass synth channel with a preset's sound, named after it.
pub fn bass_channel(preset: &str) -> Option<Channel> {
    let (name, params) = named(bass_presets(), preset)?;
    let mut channel = Channel::bass(name);
    channel.instrument = Instrument::Bass(params);
    Some(channel)
}

/// A synth channel with a preset's sound, named after it.
pub fn synth_channel(preset: &str) -> Option<Channel> {
    let (name, params) = named(synth_presets(), preset)?;
    let mut channel = Channel::synth(name);
    channel.instrument = Instrument::Synth(params);
    Some(channel)
}

fn named<T>(presets: Vec<(&'static str, T)>, wanted: &str) -> Option<(&'static str, T)> {
    presets
        .into_iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(wanted))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Project;

    #[test]
    fn every_preset_is_within_range_and_the_first_is_the_default() {
        let mut project = Project::new();
        for (name, _) in bass_presets() {
            project.add_channel(bass_channel(name).unwrap());
        }
        for (name, _) in synth_presets() {
            project.add_channel(synth_channel(name).unwrap());
        }
        let before = project.clone();
        project.sanitize();
        assert!(project == before, "a preset is out of range");
        assert_eq!(bass_presets()[0].1, BassParams::default());
        assert_eq!(synth_presets()[0].1, SynthParams::default());
        assert_eq!(bass_channel("no such sound"), None);
    }
}
