//! What moves a note's sound while it plays: two LFOs and a pitch envelope,
//! and the unison that thickens it. Shared by Fader's own instruments, and at
//! rest unless turned up, so older projects sound as they did.

use serde::{Deserialize, Serialize};

/// The most copies of an oscillator unison plays.
pub const MAX_UNISON: u8 = 7;
pub const UNISON_MAX_DETUNE: f32 = 100.0;
pub const LFO_MIN_HZ: f32 = 0.05;
pub const LFO_MAX_HZ: f32 = 30.0;
/// How far an LFO at full depth moves the cutoff, in octaves each way.
pub const LFO_CUTOFF_OCTAVES: f32 = 4.0;
/// How far an LFO at full depth moves the pitch, in semitones each way.
pub const LFO_PITCH_SEMITONES: f32 = 12.0;
pub const PITCH_ENV_MAX: f32 = 48.0;
pub const PITCH_ENV_MIN_TIME: f32 = 0.005;
pub const PITCH_ENV_MAX_TIME: f32 = 2.0;

/// Tempo-synced LFO speeds, slowest first: the name, and the beats one cycle
/// takes. Projects store the place in this list, so only add to its end.
pub const LFO_DIVISIONS: [(&str, f32); 13] = [
    ("4 bars", 16.0),
    ("2 bars", 8.0),
    ("1 bar", 4.0),
    ("1/2", 2.0),
    ("1/4 dotted", 1.5),
    ("1/4", 1.0),
    ("1/8 dotted", 0.75),
    ("1/4 triplet", 2.0 / 3.0),
    ("1/8", 0.5),
    ("1/8 triplet", 1.0 / 3.0),
    ("1/16", 0.25),
    ("1/16 triplet", 1.0 / 6.0),
    ("1/32", 0.125),
];

/// What a filter lets through.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FilterKind {
    #[default]
    Low,
    High,
    Band,
    Notch,
}

impl FilterKind {
    pub const ALL: [FilterKind; 4] = [
        FilterKind::Low,
        FilterKind::High,
        FilterKind::Band,
        FilterKind::Notch,
    ];

    pub fn label(self) -> &'static str {
        match self {
            FilterKind::Low => "Low-pass",
            FilterKind::High => "High-pass",
            FilterKind::Band => "Band-pass",
            FilterKind::Notch => "Notch",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LfoShape {
    #[default]
    Sine,
    Triangle,
    /// Starts high and falls.
    Saw,
    /// Starts low and rises.
    Ramp,
    Square,
    /// A new random level each cycle.
    Random,
}

impl LfoShape {
    pub const ALL: [LfoShape; 6] = [
        LfoShape::Sine,
        LfoShape::Triangle,
        LfoShape::Saw,
        LfoShape::Ramp,
        LfoShape::Square,
        LfoShape::Random,
    ];

    pub fn label(self) -> &'static str {
        match self {
            LfoShape::Sine => "Sine",
            LfoShape::Triangle => "Triangle",
            LfoShape::Saw => "Falling",
            LfoShape::Ramp => "Rising",
            LfoShape::Square => "Square",
            LfoShape::Random => "Random",
        }
    }

    /// Its level, -1 to 1, `phase` (0 to 1) of the way through a cycle.
    /// `random` is this cycle's random level.
    pub fn level(self, phase: f32, random: f32) -> f32 {
        match self {
            LfoShape::Sine => (phase * std::f32::consts::TAU).sin(),
            LfoShape::Triangle => 1.0 - 4.0 * ((phase + 0.25).fract() - 0.5).abs(),
            LfoShape::Saw => 1.0 - 2.0 * phase,
            LfoShape::Ramp => 2.0 * phase - 1.0,
            LfoShape::Square if phase < 0.5 => 1.0,
            LfoShape::Square => -1.0,
            LfoShape::Random => random,
        }
    }
}

/// What an LFO moves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LfoTarget {
    #[default]
    Cutoff,
    Pitch,
    Volume,
    Pan,
}

impl LfoTarget {
    pub const ALL: [LfoTarget; 4] = [
        LfoTarget::Cutoff,
        LfoTarget::Pitch,
        LfoTarget::Volume,
        LfoTarget::Pan,
    ];

    pub fn label(self) -> &'static str {
        match self {
            LfoTarget::Cutoff => "Cutoff",
            LfoTarget::Pitch => "Pitch",
            LfoTarget::Volume => "Volume",
            LfoTarget::Pan => "Pan",
        }
    }
}

/// A slow wave that moves one of a note's controls, started by each note.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lfo {
    pub shape: LfoShape,
    pub target: LfoTarget,
    /// 0 (off) to 1.
    pub depth: f32,
    /// In time with the song, at `division`; otherwise at `hz`.
    pub sync: bool,
    /// A place in [`LFO_DIVISIONS`].
    pub division: u8,
    pub hz: f32,
}

impl Default for Lfo {
    fn default() -> Self {
        Self {
            shape: LfoShape::Sine,
            target: LfoTarget::Cutoff,
            depth: 0.0,
            sync: true,
            division: 8,
            hz: 5.0,
        }
    }
}

impl Lfo {
    /// Cycles a second at a tempo.
    pub fn speed(&self, bpm: f32) -> f32 {
        if self.sync {
            let last = LFO_DIVISIONS.len() - 1;
            bpm / 60.0 / LFO_DIVISIONS[usize::from(self.division).min(last)].1
        } else {
            self.hz
        }
    }

    fn sanitize(&mut self) {
        self.depth = finite_or(self.depth, 0.0).clamp(0.0, 1.0);
        self.division = self.division.min(LFO_DIVISIONS.len() as u8 - 1);
        self.hz = finite_or(self.hz, 5.0).clamp(LFO_MIN_HZ, LFO_MAX_HZ);
    }
}

/// Starts each note off its pitch and falls onto it: the punch of an 808.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PitchEnv {
    /// Semitones from the note it starts at; 0 is off.
    pub amount: f32,
    /// Seconds to reach the note.
    pub time: f32,
}

impl Default for PitchEnv {
    fn default() -> Self {
        Self {
            amount: 0.0,
            time: 0.08,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mods {
    pub lfo1: Lfo,
    pub lfo2: Lfo,
    pub pitch_env: PitchEnv,
}

impl Default for Mods {
    fn default() -> Self {
        Self {
            lfo1: Lfo::default(),
            lfo2: Lfo {
                target: LfoTarget::Pitch,
                ..Lfo::default()
            },
            pitch_env: PitchEnv::default(),
        }
    }
}

impl Mods {
    /// True when none of it changes the sound.
    pub fn at_rest(&self) -> bool {
        self.lfo1.depth <= 0.0 && self.lfo2.depth <= 0.0 && self.pitch_env.amount == 0.0
    }

    pub fn sanitize(&mut self) {
        self.lfo1.sanitize();
        self.lfo2.sanitize();
        let env = &mut self.pitch_env;
        env.amount = finite_or(env.amount, 0.0).clamp(-PITCH_ENV_MAX, PITCH_ENV_MAX);
        env.time = finite_or(env.time, 0.08).clamp(PITCH_ENV_MIN_TIME, PITCH_ENV_MAX_TIME);
    }
}

/// Copies of each oscillator, detuned and spread across the stereo field.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Unison {
    /// 1 is off.
    pub voices: u8,
    /// Cents the outermost copies are from the note.
    pub detune: f32,
    /// 0 (all in the middle) to 1 (hard left to hard right).
    pub spread: f32,
}

impl Default for Unison {
    fn default() -> Self {
        Self {
            voices: 1,
            detune: 18.0,
            spread: 0.7,
        }
    }
}

impl Unison {
    pub fn sanitize(&mut self) {
        self.voices = self.voices.clamp(1, MAX_UNISON);
        self.detune = finite_or(self.detune, 18.0).clamp(0.0, UNISON_MAX_DETUNE);
        self.spread = finite_or(self.spread, 0.7).clamp(0.0, 1.0);
    }
}

fn finite_or(value: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value
    } else {
        fallback
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shape_stays_in_range_and_starts_where_it_says() {
        for shape in LfoShape::ALL {
            for i in 0..100 {
                let level = shape.level(i as f32 / 100.0, 0.3);
                assert!((-1.0..=1.0).contains(&level), "{shape:?} gave {level}");
            }
        }
        assert!(LfoShape::Sine.level(0.0, 0.0).abs() < 1e-6);
        assert!(LfoShape::Triangle.level(0.0, 0.0).abs() < 1e-6);
        assert_eq!(LfoShape::Triangle.level(0.25, 0.0), 1.0);
        assert_eq!(LfoShape::Saw.level(0.0, 0.0), 1.0);
        assert_eq!(LfoShape::Ramp.level(0.0, 0.0), -1.0);
    }

    #[test]
    fn a_synced_lfo_follows_the_tempo() {
        let mut lfo = Lfo::default();
        assert_eq!(LFO_DIVISIONS[usize::from(lfo.division)].0, "1/8");
        assert_eq!(lfo.speed(120.0), 4.0);
        assert_eq!(lfo.speed(60.0), 2.0);
        lfo.sync = false;
        assert_eq!(lfo.speed(120.0), 5.0);
        assert!(LFO_DIVISIONS.windows(2).all(|w| w[0].1 > w[1].1));
    }

    #[test]
    fn sanitize_brings_wild_settings_back() {
        let mut mods = Mods::default();
        assert!(mods.at_rest());
        mods.lfo1.depth = f32::NAN;
        mods.lfo2.division = 200;
        mods.pitch_env.amount = 900.0;
        mods.sanitize();
        assert_eq!(mods.lfo1.depth, 0.0);
        assert_eq!(usize::from(mods.lfo2.division), LFO_DIVISIONS.len() - 1);
        assert_eq!(mods.pitch_env.amount, PITCH_ENV_MAX);
        let mut unison = Unison {
            voices: 0,
            ..Unison::default()
        };
        unison.sanitize();
        assert_eq!(unison.voices, 1);
    }
}
