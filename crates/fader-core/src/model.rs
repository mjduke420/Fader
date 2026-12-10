use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Ticks per quarter note.
pub const PPQ: u32 = 96;
pub const TICKS_PER_STEP: u32 = PPQ / 4;
pub const STEPS_PER_BAR: u32 = 16;
pub const TICKS_PER_BAR: u32 = TICKS_PER_STEP * STEPS_PER_BAR;
/// Master (index 0) plus eight insert tracks.
/// Mixer tracks a new project starts with: the master and eight inserts.
pub const MIXER_TRACKS: usize = 9;
/// The most a mixer can grow to: the master and a hundred inserts.
pub const MAX_MIXER_TRACKS: usize = 101;
pub const PLAYLIST_TRACKS: usize = 12;
/// The pitch a channel-rack step plays (C5 in Fader's note names).
pub const ROOT_NOTE: u8 = 60;
pub const MAX_PATTERN_BARS: u32 = 8;
/// Limits applied to loaded projects, so a hostile file cannot exhaust memory.
pub const MAX_CHANNELS: usize = 256;
pub const MAX_PATTERNS: usize = 999;
pub const MAX_CLIPS: usize = 10_000;
pub const MAX_NAME_LEN: usize = 64;
pub const MAX_NOTES_PER_CHANNEL: usize = 10_000;
pub const MIN_BPM: f32 = 40.0;
pub const MAX_BPM: f32 = 300.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    /// Start, in ticks from the beginning of the pattern.
    pub start: u32,
    /// Length in ticks.
    pub len: u32,
    pub pitch: u8,
    /// Loudness, 1..127.
    pub vel: u8,
    /// Pan of this note on top of its channel's: -1 (left) .. 1 (right).
    #[serde(default)]
    pub pan: f32,
    /// A slide note makes no sound of its own: it glides the notes already
    /// playing on its channel to its pitch, over its length.
    #[serde(default)]
    pub slide: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Wave {
    Sine,
    Triangle,
    Saw,
    Square,
    Noise,
}

impl Wave {
    pub const ALL: [Wave; 5] = [
        Wave::Sine,
        Wave::Triangle,
        Wave::Saw,
        Wave::Square,
        Wave::Noise,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Wave::Sine => "Sine",
            Wave::Triangle => "Triangle",
            Wave::Saw => "Saw",
            Wave::Square => "Square",
            Wave::Noise => "Noise",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Osc {
    pub wave: Wave,
    /// Semitones.
    pub coarse: i32,
    /// Cents.
    pub fine: f32,
    pub level: f32,
}

/// A three-oscillator subtractive synth.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SynthParams {
    pub osc: [Osc; 3],
    /// Seconds.
    pub attack: f32,
    pub decay: f32,
    /// 0..1.
    pub sustain: f32,
    pub release: f32,
    /// Low-pass cutoff in Hz.
    pub cutoff: f32,
    /// 0..1.
    pub resonance: f32,
}

impl Default for SynthParams {
    fn default() -> Self {
        Self {
            osc: [
                Osc {
                    wave: Wave::Saw,
                    coarse: 0,
                    fine: 0.0,
                    level: 0.8,
                },
                Osc {
                    wave: Wave::Saw,
                    coarse: 0,
                    fine: 9.0,
                    level: 0.6,
                },
                Osc {
                    wave: Wave::Square,
                    coarse: -12,
                    fine: 0.0,
                    level: 0.4,
                },
            ],
            attack: 0.005,
            decay: 0.25,
            sustain: 0.6,
            release: 0.2,
            cutoff: 4000.0,
            resonance: 0.2,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SamplerParams {
    pub path: Option<PathBuf>,
    /// The pitch at which the sample plays unchanged.
    pub root: u8,
    /// One-shots play to the end and ignore note-off (drums).
    pub one_shot: bool,
}

impl Default for SamplerParams {
    fn default() -> Self {
        Self {
            path: None,
            root: ROOT_NOTE,
            one_shot: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Instrument {
    Sampler(SamplerParams),
    Synth(SynthParams),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Channel {
    pub name: String,
    pub instrument: Instrument,
    /// Linear gain, 0..1.25.
    pub volume: f32,
    /// -1 (left) .. 1 (right).
    pub pan: f32,
    pub mute: bool,
    /// Index into `Project::mixer`; 0 is the master.
    pub mixer_track: usize,
    /// A colour picked for the channel, as a place in the colour palette.
    /// Without one the channel takes a colour from its position in the rack.
    #[serde(default)]
    pub colour: Option<usize>,
}

impl Channel {
    pub fn sampler(name: impl Into<String>, path: Option<PathBuf>) -> Self {
        Self {
            name: name.into(),
            instrument: Instrument::Sampler(SamplerParams {
                path,
                ..Default::default()
            }),
            volume: 0.8,
            pan: 0.0,
            mute: false,
            mixer_track: 0,
            colour: None,
        }
    }

    pub fn synth(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            instrument: Instrument::Synth(SynthParams::default()),
            volume: 0.8,
            pan: 0.0,
            mute: false,
            mixer_track: 0,
            colour: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pattern {
    pub name: String,
    pub bars: u32,
    /// Notes per channel, indexed like `Project::channels`.
    pub notes: Vec<Vec<Note>>,
}

impl Pattern {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            bars: 1,
            notes: Vec::new(),
        }
    }

    pub fn ticks(&self) -> u32 {
        self.bars.clamp(1, MAX_PATTERN_BARS) * TICKS_PER_BAR
    }

    pub fn notes(&self, channel: usize) -> &[Note] {
        self.notes.get(channel).map_or(&[], Vec::as_slice)
    }

    pub fn notes_mut(&mut self, channel: usize) -> &mut Vec<Note> {
        if self.notes.len() <= channel {
            self.notes.resize(channel + 1, Vec::new());
        }
        &mut self.notes[channel]
    }

    pub fn is_empty(&self) -> bool {
        self.notes.iter().all(Vec::is_empty)
    }
}

/// A pattern placed on the playlist.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub pattern: usize,
    pub track: usize,
    /// Start, in bars.
    pub bar: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FilterFx {
    pub on: bool,
    pub cutoff: f32,
    pub resonance: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DelayFx {
    pub on: bool,
    /// Delay time in sixteenth-note steps, tempo-synced.
    pub steps: u32,
    pub feedback: f32,
    pub mix: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReverbFx {
    pub on: bool,
    pub size: f32,
    pub damp: f32,
    pub mix: f32,
}

pub const EQ_BANDS: usize = 5;
/// The most a band can boost or cut, in dB.
pub const EQ_MAX_GAIN: f32 = 18.0;
pub const EQ_MIN_FREQ: f32 = 20.0;
pub const EQ_MAX_FREQ: f32 = 20_000.0;
pub const EQ_MIN_Q: f32 = 0.3;
pub const EQ_MAX_Q: f32 = 8.0;

/// What an EQ band does around its frequency.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EqShape {
    /// Raises or lowers everything below the frequency.
    LowShelf,
    /// Raises or lowers a hump around the frequency.
    Peak,
    /// Raises or lowers everything above the frequency.
    HighShelf,
}

impl EqShape {
    pub const ALL: [EqShape; 3] = [EqShape::LowShelf, EqShape::Peak, EqShape::HighShelf];

    pub fn label(self) -> &'static str {
        match self {
            EqShape::LowShelf => "Low shelf",
            EqShape::Peak => "Peak",
            EqShape::HighShelf => "High shelf",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct EqBand {
    pub shape: EqShape,
    /// Hz.
    pub freq: f32,
    /// Boost or cut in dB; 0 leaves the sound alone.
    pub gain: f32,
    /// Width: low is broad, high is narrow.
    pub q: f32,
}

/// A five-band parametric equaliser.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EqFx {
    pub on: bool,
    pub bands: [EqBand; EQ_BANDS],
}

impl Default for EqFx {
    fn default() -> Self {
        let band = |shape, freq| EqBand {
            shape,
            freq,
            gain: 0.0,
            q: 1.0,
        };
        Self {
            on: false,
            bands: [
                band(EqShape::LowShelf, 80.0),
                band(EqShape::Peak, 300.0),
                band(EqShape::Peak, 1_000.0),
                band(EqShape::Peak, 3_500.0),
                band(EqShape::HighShelf, 10_000.0),
            ],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrackFx {
    #[serde(default)]
    pub eq: EqFx,
    pub filter: FilterFx,
    pub delay: DelayFx,
    pub reverb: ReverbFx,
}

impl Default for TrackFx {
    fn default() -> Self {
        Self {
            eq: EqFx::default(),
            filter: FilterFx {
                on: false,
                cutoff: 2000.0,
                resonance: 0.2,
            },
            delay: DelayFx {
                on: false,
                steps: 3,
                feedback: 0.35,
                mix: 0.3,
            },
            reverb: ReverbFx {
                on: false,
                size: 0.6,
                damp: 0.5,
                mix: 0.25,
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MixTrack {
    pub name: String,
    pub volume: f32,
    pub pan: f32,
    pub mute: bool,
    pub fx: TrackFx,
    /// The mixer track this one plays into: the master (0) or another
    /// insert, whose effects it then shares.
    #[serde(default)]
    pub output: usize,
}

impl MixTrack {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            volume: 0.8,
            pan: 0.0,
            mute: false,
            fx: TrackFx::default(),
            output: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub bpm: f32,
    pub channels: Vec<Channel>,
    pub patterns: Vec<Pattern>,
    pub clips: Vec<Clip>,
    pub mixer: Vec<MixTrack>,
    /// Curves on the playlist that move knobs and switches as the song plays.
    #[serde(default)]
    pub automation: Vec<crate::automation::AutomationClip>,
    /// Names given to playlist tracks; a missing or blank one is "Track N".
    #[serde(default)]
    pub track_names: Vec<String>,
}
