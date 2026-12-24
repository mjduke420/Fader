//! Genre templates: a short song to start from, with its drums, bass, chords,
//! mixer and a build into a drop already set up. Each also gives its drums as
//! a kit to add to any project.

use super::sampler_for;
use super::starter::kit_sample;
use fader_core::groove::Ramp;
use fader_core::presets::{bass_channel, synth_channel};
use fader_core::singing::Scale;
use fader_core::{
    ArpMode, Channel, ChordKind, Clip, Instrument, Note, Project, SongKey, MAX_CHANNELS,
    TICKS_PER_BAR, TICKS_PER_STEP,
};
use std::path::PathBuf;

/// Mixer tracks a template uses, after the master.
const DRUMS: usize = 1;
const BASS: usize = 2;
const CHORDS: usize = 3;
const LEAD: usize = 4;
const EFFECTS: usize = 5;
const TRACK_NAMES: [&str; 5] = ["Drums", "Bass", "Chords", "Lead", "Effects"];

/// Bars of chords before the drop; the build fills the last two.
const INTRO_BARS: u32 = 4;
const DROP_BARS: u32 = 8;

/// One drum: its channel's name, its kit sound, and the steps of one bar it
/// plays on, each with how hard.
struct Drum {
    name: &'static str,
    sound: &'static str,
    steps: &'static [(u32, u8)],
}

/// A note as (step, length in steps, pitch).
type Line = &'static [(u32, u32, u8)];

pub struct Template {
    pub name: &'static str,
    pub tip: &'static str,
    bpm: f32,
    swing: f32,
    key: SongKey,
    /// The kick is always the first.
    drums: &'static [Drum],
    /// Steps of the first bar where the hat rolls, and how many notes.
    rolls: &'static [(u32, u32)],
    bass: &'static str,
    /// Two bars of bass.
    bass_line: Line,
    chords: &'static str,
    /// The lowest note of each bar's chord, over four bars.
    roots: [u8; 4],
    /// The chords again on a pluck, run through the arpeggiator.
    arp: Option<ArpMode>,
    /// How far the kick ducks the bass and chords.
    duck: f32,
    /// OTT on the bass, 0 for none.
    ott: f32,
}

const EIGHTHS: &[(u32, u8)] = &[
    (0, 90),
    (2, 70),
    (4, 90),
    (6, 70),
    (8, 90),
    (10, 70),
    (12, 90),
    (14, 70),
];

pub const TEMPLATES: [Template; 4] = [
    Template {
        name: "Drum and bass",
        tip: "174 bpm: a two-step break, a reese bass and dark pads",
        bpm: 174.0,
        swing: 0.1,
        key: SongKey {
            root: 5,
            scale: Scale::Minor,
        },
        drums: &[
            Drum {
                name: "Kick",
                sound: "Punch Kick",
                steps: &[(0, 120), (10, 112)],
            },
            Drum {
                name: "Snare",
                sound: "Break Snare",
                steps: &[(4, 120), (7, 38), (9, 44), (12, 120)],
            },
            Drum {
                name: "Hat",
                sound: "Closed Hat",
                steps: EIGHTHS,
            },
            Drum {
                name: "Open hat",
                sound: "Open Hat",
                steps: &[],
            },
            Drum {
                name: "Ride",
                sound: "Ride",
                steps: &[],
            },
        ],
        rolls: &[],
        bass: "Reese",
        bass_line: &[(0, 10, 29), (10, 6, 32), (16, 12, 25), (28, 4, 27)],
        chords: "Soft pad",
        roots: [53, 49, 56, 51],
        arp: None,
        duck: 0.6,
        ott: 0.0,
    },
    Template {
        name: "House and EDM",
        tip: "126 bpm: four on the floor, wide pumping chords and an arpeggio",
        bpm: 126.0,
        swing: 0.0,
        key: SongKey {
            root: 9,
            scale: Scale::Minor,
        },
        drums: &[
            Drum {
                name: "Kick",
                sound: "Punch Kick",
                steps: &[(0, 120), (4, 120), (8, 120), (12, 120)],
            },
            Drum {
                name: "Clap",
                sound: "Clap",
                steps: &[(4, 105), (12, 105)],
            },
            Drum {
                name: "Hat",
                sound: "Closed Hat",
                steps: &[(0, 60), (4, 60), (8, 60), (12, 60), (15, 50)],
            },
            Drum {
                name: "Open hat",
                sound: "Open Hat",
                steps: &[(2, 85), (6, 85), (10, 85), (14, 85)],
            },
            Drum {
                name: "Shaker",
                sound: "Shaker",
                steps: &[],
            },
        ],
        rolls: &[],
        bass: "Classic",
        bass_line: &[
            (2, 2, 33),
            (6, 2, 33),
            (10, 2, 33),
            (14, 2, 33),
            (18, 2, 29),
            (22, 2, 29),
            (26, 2, 29),
            (30, 2, 31),
        ],
        chords: "Supersaw",
        roots: [57, 53, 60, 55],
        arp: Some(ArpMode::UpDown),
        duck: 0.85,
        ott: 0.0,
    },
    Template {
        name: "Trap",
        tip: "140 bpm, half time: hat rolls, sliding 808s and a dark pluck",
        bpm: 140.0,
        swing: 0.0,
        key: SongKey {
            root: 6,
            scale: Scale::HarmonicMinor,
        },
        drums: &[
            Drum {
                name: "Kick",
                sound: "Kick",
                steps: &[(0, 120), (6, 105), (11, 110)],
            },
            Drum {
                name: "Snare",
                sound: "Trap Snare",
                steps: &[(8, 120)],
            },
            Drum {
                name: "Hat",
                sound: "Closed Hat",
                steps: EIGHTHS,
            },
            Drum {
                name: "Open hat",
                sound: "Open Hat",
                steps: &[(13, 70)],
            },
            Drum {
                name: "Rim",
                sound: "Rim",
                steps: &[],
            },
        ],
        rolls: &[(6, 3), (14, 4)],
        bass: "808",
        // The last notes overlap, so the 808 slides.
        bass_line: &[
            (0, 6, 30),
            (6, 4, 30),
            (11, 5, 33),
            (16, 11, 26),
            (26, 6, 25),
        ],
        chords: "Pluck",
        roots: [54, 50, 57, 49],
        arp: Some(ArpMode::Down),
        duck: 0.4,
        ott: 0.0,
    },
    Template {
        name: "Dubstep",
        tip: "140 bpm, half time: a heavy snare and a wobbling bass",
        bpm: 140.0,
        swing: 0.0,
        key: SongKey {
            root: 4,
            scale: Scale::Minor,
        },
        drums: &[
            Drum {
                name: "Kick",
                sound: "Punch Kick",
                steps: &[(0, 122), (3, 95)],
            },
            Drum {
                name: "Snare",
                sound: "Break Snare",
                steps: &[(8, 124)],
            },
            Drum {
                name: "Hat",
                sound: "Closed Hat",
                steps: &[(2, 70), (5, 60), (6, 80), (10, 75), (13, 60), (14, 80)],
            },
            Drum {
                name: "Open hat",
                sound: "Open Hat",
                steps: &[],
            },
            Drum {
                name: "Clap",
                sound: "Clap",
                steps: &[(8, 85)],
            },
        ],
        rolls: &[],
        bass: "Wobble",
        bass_line: &[(0, 8, 28), (10, 6, 28), (16, 8, 31), (26, 6, 26)],
        chords: "Soft pad",
        roots: [52, 48, 55, 50],
        arp: None,
        duck: 0.7,
        ott: 0.3,
    },
];

impl Template {
    /// The drums as channels, without any notes.
    fn kit(&self, library: &[PathBuf]) -> Vec<Channel> {
        let drums = self.drums.iter();
        drums
            .map(|drum| {
                let mut channel = kit_channel(library, drum.name, drum.sound);
                if let Instrument::Sampler(params) = &mut channel.instrument {
                    // The closed hat stops the open one, as on a real kit.
                    params.cut = u8::from(drum.name.to_lowercase().contains("hat"));
                }
                channel
            })
            .collect()
    }

    /// Adds the drums to a project. False if its rack has no room.
    pub fn add_kit(&self, project: &mut Project, library: &[PathBuf]) -> bool {
        if project.channels.len() + self.drums.len() > MAX_CHANNELS {
            return false;
        }
        let drums = project.mixer.iter().position(|t| t.name == "Drums");
        for mut channel in self.kit(library) {
            channel.mixer_track = drums.unwrap_or(0);
            project.add_channel(channel);
        }
        true
    }

    /// The whole song: a build out of the chords, then a drop.
    pub fn project(&self, library: &[PathBuf]) -> Project {
        let mut p = Project::new();
        p.bpm = self.bpm;
        p.key = self.key;
        for (track, name) in TRACK_NAMES.iter().enumerate() {
            p.mixer[track + 1].name = (*name).to_string();
        }

        let drums: Vec<usize> = self
            .kit(library)
            .into_iter()
            .map(|channel| on_track(&mut p, channel, DRUMS))
            .collect();
        let bass = bass_channel(self.bass).unwrap_or_else(|| Channel::bass(self.bass));
        let bass = Channel {
            name: "Bass".to_string(),
            ..bass
        };
        let bass = on_track(&mut p, bass, BASS);
        let chords = synth_channel(self.chords).unwrap_or_else(|| Channel::synth(self.chords));
        let mut chords = Channel {
            name: "Chords".to_string(),
            volume: 0.5,
            ..chords
        };
        let mut lead = None;
        if let Some(mode) = self.arp {
            let mut pluck = synth_channel("Pluck").unwrap_or_else(|| Channel::synth("Pluck"));
            pluck.name = "Arpeggio".to_string();
            pluck.volume = 0.45;
            pluck.arp.on = true;
            pluck.arp.mode = mode;
            pluck.arp.octaves = 2;
            lead = Some(pluck);
        }
        // A pluck that already runs needs no second one holding the chords.
        if self.chords == "Pluck" {
            chords = lead.take().unwrap_or(chords);
        }
        let chords = on_track(&mut p, chords, CHORDS);
        let lead = lead.map(|channel| on_track(&mut p, channel, LEAD));
        let [riser, impact, sub, crash] = [
            ("Riser", "Riser"),
            ("Impact", "Impact"),
            ("Sub drop", "Sub Drop"),
            ("Crash", "Crash"),
        ]
        .map(|(name, sound)| {
            let mut channel = kit_channel(library, name, sound);
            channel.volume = 0.5;
            on_track(&mut p, channel, EFFECTS)
        });

        // Pattern 1: the drums, two bars.
        p.patterns[0].name = "Drums".to_string();
        p.patterns[0].bars = 2;
        for (drum, &channel) in self.drums.iter().zip(&drums) {
            for bar in 0..2 {
                for &(step, vel) in drum.steps {
                    let mut hit = note(bar * 16 + step, 1, fader_core::ROOT_NOTE);
                    hit.vel = vel;
                    p.patterns[0].notes_mut(channel).push(hit);
                }
            }
        }
        if let Some(hat) = self.drums.iter().position(|d| d.name == "Hat") {
            for &(step, count) in self.rolls {
                p.roll_step(0, drums[hat], step, count, Ramp::Up);
            }
        }

        let bass_pattern = named_pattern(&mut p, "Bass", 2);
        let line = self.bass_line.iter();
        *p.patterns[bass_pattern].notes_mut(bass) = line
            .map(|&(step, len, pitch)| note(step, len, pitch))
            .collect();

        let chord_pattern = named_pattern(&mut p, "Chords", INTRO_BARS);
        let mut held = Vec::new();
        for (bar, root) in (0..).zip(self.roots) {
            let chord = ChordKind::InKeySeventh.pitches(root, self.key);
            held.extend(chord.into_iter().map(|pitch| note(bar * 16, 16, pitch)));
        }
        if let Some(lead) = lead {
            *p.patterns[chord_pattern].notes_mut(lead) = held.clone();
        }
        *p.patterns[chord_pattern].notes_mut(chords) = held;

        // Two bars of riser and a snare that doubles its speed as it goes.
        let build = named_pattern(&mut p, "Build", 2);
        p.patterns[build].notes_mut(riser).push(note(0, 32, 60));
        *p.patterns[build].notes_mut(drums[1]) = snare_build();
        let hit = named_pattern(&mut p, "Drop hit", 1);
        for channel in [impact, sub, crash] {
            p.patterns[hit].notes_mut(channel).push(note(0, 16, 60));
        }
        for pattern in &mut p.patterns {
            pattern.swing = self.swing;
        }

        for (track, name) in ["Drums", "Bass", "Chords", "Build"].into_iter().enumerate() {
            p.set_track_name(track, name);
        }
        let end = INTRO_BARS + DROP_BARS;
        let mut place = |pattern, track, from: u32, bars: usize| {
            let starts = (from..end).step_by(bars);
            p.clips.extend(starts.map(|bar| Clip {
                pattern,
                track,
                bar,
            }));
        };
        place(0, 0, INTRO_BARS, 2);
        place(bass_pattern, 1, INTRO_BARS, 2);
        place(chord_pattern, 2, 0, INTRO_BARS as usize);
        for (pattern, bar) in [(build, INTRO_BARS - 2), (hit, INTRO_BARS)] {
            p.clips.push(Clip {
                pattern,
                track: 3,
                bar,
            });
        }

        for track in [BASS, CHORDS, LEAD] {
            let duck = &mut p.mixer[track].fx.duck;
            duck.on = true;
            duck.source = Some(drums[0]);
            duck.depth = self.duck;
            duck.release = 0.2;
        }
        let ott = &mut p.mixer[BASS].fx.ott;
        ott.on = self.ott > 0.0;
        if ott.on {
            ott.depth = self.ott;
        }
        for track in [CHORDS, LEAD] {
            let reverb = &mut p.mixer[track].fx.reverb;
            reverb.on = true;
            reverb.mix = 0.2;
        }
        p
    }
}

/// A sampler playing one of Fader's own sounds, empty if it is missing.
fn kit_channel(library: &[PathBuf], name: &str, sound: &str) -> Channel {
    match kit_sample(library, sound) {
        Some(path) => sampler_for(name, &path),
        None => Channel::sampler(name, None),
    }
}

fn on_track(project: &mut Project, mut channel: Channel, track: usize) -> usize {
    channel.mixer_track = track;
    project.add_channel(channel)
}

fn named_pattern(project: &mut Project, name: &str, bars: u32) -> usize {
    let index = project.add_pattern();
    project.patterns[index].name = name.to_string();
    project.patterns[index].bars = bars;
    index
}

fn note(step: u32, steps: u32, pitch: u8) -> Note {
    Note {
        start: step * TICKS_PER_STEP,
        len: steps * TICKS_PER_STEP,
        pitch,
        vel: 100,
        pan: 0.0,
        slide: false,
    }
}

/// Quarter notes, then eighths, sixteenths and thirty-seconds, half a bar
/// each, getting louder.
fn snare_build() -> Vec<Note> {
    let half = TICKS_PER_BAR / 2;
    let mut hits = Vec::new();
    for (part, steps_apart) in (0..).zip([TICKS_PER_STEP * 4, 48, 24, 12]) {
        for start in (part * half..(part + 1) * half).step_by(steps_apart as usize) {
            hits.push(Note {
                start,
                len: steps_apart,
                vel: (40 + start * 70 / (2 * TICKS_PER_BAR)) as u8,
                ..note(0, 1, fader_core::ROOT_NOTE)
            });
        }
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;
    use fader_engine::{kit, Sample, Snapshot};
    use std::sync::Arc;

    #[test]
    fn every_template_is_in_range_in_key_and_uses_real_sounds() {
        for template in &TEMPLATES {
            let mut p = template.project(&[]);
            let before = p.clone();
            p.sanitize();
            assert!(p == before, "{} is out of range", template.name);
            for drum in template.drums {
                assert!(kit::sound(drum.sound).is_some(), "{}", drum.sound);
            }
            assert_eq!(template.drums[0].name, "Kick");
            for name in [template.bass, template.chords] {
                let found = bass_channel(name).or_else(|| synth_channel(name));
                assert!(found.is_some(), "no preset called {name}");
            }
            let lines = template.bass_line.iter().map(|n| n.2);
            for pitch in lines.chain(template.roots) {
                assert!(template.key.allows(pitch), "{}: {pitch}", template.name);
            }
        }
    }

    #[test]
    fn a_kit_joins_a_project_without_changing_what_is_there() {
        let mut p = Project::new();
        p.add_channel(Channel::synth("Mine"));
        assert!(TEMPLATES[2].add_kit(&mut p, &[]));
        assert_eq!(p.channels.len(), 1 + TEMPLATES[2].drums.len());
        assert_eq!(p.channels[0].name, "Mine");
        while p.channels.len() < MAX_CHANNELS {
            p.add_channel(Channel::synth("Full"));
        }
        assert!(!TEMPLATES[0].add_kit(&mut p, &[]));
        assert_eq!(p.channels.len(), MAX_CHANNELS);
    }

    #[test]
    fn every_template_plays_with_the_drop_louder_than_the_start() {
        let root = std::env::temp_dir().join(format!("fader-templates-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        kit::install(&root).expect("kit installs");
        for template in &TEMPLATES {
            let p = template.project(std::slice::from_ref(&root));
            let samples = p.channels.iter().map(|c| match &c.instrument {
                Instrument::Sampler(s) => {
                    let path = s.path.as_ref().expect("a sound for every drum");
                    Some(Arc::new(Sample::load(path).expect("it loads")))
                }
                _ => None,
            });
            let snapshot = Snapshot::new(p.clone(), samples.collect());
            let audio = fader_engine::render_offline(snapshot, 48_000, true, 0, 0.5);
            let bar = (240.0 / p.bpm * 48_000.0) as usize * 2;
            let level = |from: usize| {
                let part = &audio[from * bar..(from + 1) * bar];
                (part.iter().map(|s| s * s).sum::<f32>() / bar as f32).sqrt()
            };
            let (start, drop) = (level(0), level(INTRO_BARS as usize + 1));
            assert!(start > 0.005, "{}: silent start {start}", template.name);
            assert!(drop > start, "{}: {start} then {drop}", template.name);
            let peak = audio.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            assert!(peak <= 1.0, "{}: {peak}", template.name);
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
