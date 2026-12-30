use crate::modulation::{FilterKind, Mods, Unison};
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
    /// Filter cutoff in Hz.
    pub cutoff: f32,
    /// 0..1.
    pub resonance: f32,
    #[serde(default)]
    pub filter: FilterKind,
    #[serde(default)]
    pub unison: Unison,
    #[serde(default)]
    pub mods: Mods,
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
            filter: FilterKind::Low,
            unison: Unison::default(),
            mods: Mods::default(),
        }
    }
}

/// A monophonic bass synth: one or two oscillators and a sub, a 24 dB
/// resonant filter with its own envelope, drive, and glide between
/// overlapping notes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BassParams {
    /// `Wave::Saw` or `Wave::Square` sound best; any wave works.
    pub wave: Wave,
    /// Level of a sine at the note's own pitch, for weight, 0..1.
    pub sub: f32,
    /// Level of a second oscillator, detuned for a thick "reese" bass, 0..1.
    pub reese: f32,
    /// How far the second oscillator is detuned, in cents.
    pub detune: f32,
    /// Filter cutoff in Hz before the filter envelope.
    pub cutoff: f32,
    /// 0..1.
    pub resonance: f32,
    /// How far the filter envelope opens the cutoff, in octaves.
    pub env_amount: f32,
    /// Seconds for the filter envelope to fall back.
    pub env_decay: f32,
    /// Saturation after the filter, 0..1.
    pub drive: f32,
    /// Seconds to glide from one note to the next when they overlap.
    pub glide: f32,
    pub attack: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
    #[serde(default)]
    pub filter: FilterKind,
    /// Thickens the oscillators; the sub stays single, in the middle.
    #[serde(default)]
    pub unison: Unison,
    #[serde(default)]
    pub mods: Mods,
}

impl Default for BassParams {
    fn default() -> Self {
        Self {
            wave: Wave::Saw,
            sub: 0.6,
            reese: 0.0,
            detune: 14.0,
            cutoff: 280.0,
            resonance: 0.45,
            env_amount: 3.0,
            env_decay: 0.22,
            drive: 0.3,
            glide: 0.06,
            attack: 0.002,
            decay: 0.3,
            sustain: 0.8,
            release: 0.08,
            filter: FilterKind::Low,
            unison: Unison::default(),
            mods: Mods::default(),
        }
    }
}

pub const BASS_MAX_ENV_OCTAVES: f32 = 7.0;
pub const BASS_MAX_GLIDE: f32 = 1.0;
pub const BASS_MAX_DETUNE: f32 = 50.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SamplerParams {
    pub path: Option<PathBuf>,
    /// The pitch at which the sample plays unchanged.
    pub root: u8,
    /// One-shots play to the end and ignore note-off (drums).
    pub one_shot: bool,
    /// Semitones up or down, fractions for fine tuning (808s in key).
    #[serde(default)]
    pub tune: f32,
    /// Where in the sample to start, 0 (the top) to 1 (the end).
    #[serde(default)]
    pub start: f32,
    /// Plays the sample backwards, from its end (or from `start` counted
    /// from the end).
    #[serde(default)]
    pub reverse: bool,
    /// Seconds to fade in.
    #[serde(default)]
    pub attack: f32,
    /// Seconds to fade out over once started (to shorten a long 808 or
    /// crash); 0 lets the sample play out whole.
    #[serde(default)]
    pub decay: f32,
    /// Seconds a note that is not a one-shot fades out over after its end.
    #[serde(default = "default_sampler_release")]
    pub release: f32,
    /// Channels in the same cut group (1 to 8) stop each other, as an open
    /// hat is stopped by the closed one; 0 for none.
    #[serde(default)]
    pub cut: u8,
    /// One note at a time: each note stops the one before, and with glide
    /// set, overlapping notes slide into each other (808 slides).
    #[serde(default)]
    pub mono: bool,
    /// Mono only: seconds an overlapping note takes to glide to its pitch.
    #[serde(default)]
    pub glide: f32,
    /// The tempo the sample was recorded at, to follow the song's without
    /// changing pitch; 0 plays it at its own speed.
    #[serde(default)]
    pub follow_bpm: f32,
    /// Where each slice of a break starts, 0 to 1 of the way through. When
    /// there are any, each key from the root up plays one at its own pitch.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slices: Vec<f32>,
    /// Its LFOs have no cutoff to move: the sampler has no filter.
    #[serde(default)]
    pub mods: Mods,
}

pub const SAMPLER_MAX_TUNE: f32 = 24.0;
pub const SAMPLER_MAX_ATTACK: f32 = 2.0;
pub const SAMPLER_MAX_DECAY: f32 = 10.0;
pub const SAMPLER_MAX_RELEASE: f32 = 5.0;
pub const SAMPLER_MAX_GLIDE: f32 = 1.0;
pub const CUT_GROUPS: u8 = 8;

fn default_key_lock() -> bool {
    true
}

fn default_sampler_release() -> f32 {
    0.05
}

impl Default for SamplerParams {
    fn default() -> Self {
        Self {
            path: None,
            root: ROOT_NOTE,
            one_shot: true,
            tune: 0.0,
            start: 0.0,
            reverse: false,
            attack: 0.0,
            decay: 0.0,
            release: default_sampler_release(),
            cut: 0,
            mono: false,
            glide: 0.0,
            follow_bpm: 0.0,
            slices: Vec::new(),
            mods: Mods::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Instrument {
    Sampler(SamplerParams),
    Synth(SynthParams),
    Bass(BassParams),
    Plugin(crate::plugin::PluginParams),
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
    /// Plays held notes one after another.
    #[serde(default)]
    pub arp: crate::arp::Arp,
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
            arp: crate::arp::Arp::default(),
        }
    }

    pub fn bass(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            instrument: Instrument::Bass(BassParams::default()),
            volume: 0.8,
            pan: 0.0,
            mute: false,
            mixer_track: 0,
            colour: None,
            arp: crate::arp::Arp::default(),
        }
    }

    /// A channel played by the plugin with this id.
    pub fn plugin(name: impl Into<String>, id: &str, plugin: &str) -> Self {
        Self {
            instrument: Instrument::Plugin(crate::plugin::PluginParams {
                id: id.into(),
                name: plugin.into(),
                ..Default::default()
            }),
            ..Self::synth(name)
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
            arp: crate::arp::Arp::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pattern {
    pub name: String,
    pub bars: u32,
    /// How far every second 16th is pushed late, 0 (straight) to 1 (half a
    /// step, a dotted feel); about 0.67 is a triplet shuffle.
    #[serde(default)]
    pub swing: f32,
    /// Notes per channel, indexed like `Project::channels`.
    pub notes: Vec<Vec<Note>>,
}

impl Pattern {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            bars: 1,
            swing: 0.0,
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
    #[serde(default)]
    pub kind: FilterKind,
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

/// The gate threshold that means "gate off", in dB.
pub const AMP_GATE_OFF: f32 = -96.0;
pub const AMP_GATE_MAX: f32 = -20.0;
/// Range of the tone controls, in dB either way.
pub const AMP_TONE_RANGE: f32 = 12.0;
pub const AMP_LEVEL_MIN: f32 = -30.0;
pub const AMP_LEVEL_MAX: f32 = 12.0;

/// A guitar amp: noise gate, overdrive pedal, two preamp stages, a tone
/// stack, a power amp with presence, and a speaker cabinet.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AmpFx {
    pub on: bool,
    /// Noise gate threshold in dB; `AMP_GATE_OFF` leaves the gate open.
    pub gate: f32,
    /// The overdrive pedal in front of the amp, 0 (bypassed) .. 1.
    pub boost: f32,
    /// Preamp gain, 0 (clean) .. 1 (high gain).
    pub gain: f32,
    /// Tone stack, in dB.
    pub bass: f32,
    pub mid: f32,
    pub treble: f32,
    /// Top-end lift in the power amp, 0..1.
    pub presence: f32,
    /// Runs the sound through a 4x12 speaker cabinet.
    pub cab: bool,
    /// Output level in dB.
    pub level: f32,
}

impl Default for AmpFx {
    fn default() -> Self {
        Self {
            on: false,
            gate: -70.0,
            boost: 0.0,
            gain: 0.5,
            bass: 2.0,
            mid: -1.0,
            treble: 2.0,
            presence: 0.4,
            cab: true,
            level: -6.0,
        }
    }
}

impl AmpFx {
    /// Ready-made amp settings, by name, each switched on.
    pub fn presets() -> [(&'static str, AmpFx); 5] {
        let preset = |gate, boost, gain, bass, mid, treble, presence, level| AmpFx {
            on: true,
            gate,
            boost,
            gain,
            bass,
            mid,
            treble,
            presence,
            cab: true,
            level,
        };
        [
            (
                "Clean",
                preset(AMP_GATE_OFF, 0.0, 0.08, 2.0, 0.0, 3.0, 0.3, -2.0),
            ),
            ("Crunch", preset(-70.0, 0.0, 0.45, 1.0, 2.0, 1.0, 0.4, -6.0)),
            ("Lead", preset(-62.0, 0.5, 0.75, 0.0, 4.0, 2.0, 0.6, -9.0)),
            (
                "Djent",
                preset(-50.0, 0.9, 0.9, -2.0, -4.0, 4.0, 0.8, -10.0),
            ),
            (
                "Fuzz bass",
                preset(-65.0, 0.6, 0.6, 6.0, -2.0, -6.0, 0.2, -8.0),
            ),
        ]
    }
}

pub const CRUSH_MIN_BITS: f32 = 1.0;
pub const CRUSH_MAX_BITS: f32 = 16.0;
pub const CRUSH_MIN_RATE: f32 = 200.0;
pub const CRUSH_MAX_RATE: f32 = 48_000.0;

/// A bitcrusher: fewer bits makes the sound grainy, a lower rate makes it
/// buzz and alias like an old sampler.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CrushFx {
    pub on: bool,
    /// Bit depth, `CRUSH_MIN_BITS..=CRUSH_MAX_BITS`; fractions step smoothly.
    pub bits: f32,
    /// The rate the sound is held at, in Hz.
    pub rate: f32,
    /// 0 (dry) .. 1 (fully crushed).
    pub mix: f32,
}

impl Default for CrushFx {
    fn default() -> Self {
        Self {
            on: false,
            bits: 8.0,
            rate: 11_025.0,
            mix: 1.0,
        }
    }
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
    /// First in the chain, as a guitar amp would be.
    #[serde(default)]
    pub amp: AmpFx,
    #[serde(default)]
    pub eq: EqFx,
    pub filter: FilterFx,
    /// Projects saved before the bitcrusher existed load with it off.
    #[serde(default)]
    pub crush: CrushFx,
    #[serde(default)]
    pub saturate: crate::dynamics::SaturatorFx,
    /// Before the delay and reverb, so their tails are not pulled up.
    #[serde(default)]
    pub ott: crate::dynamics::OttFx,
    pub delay: DelayFx,
    pub reverb: ReverbFx,
    /// Dips the track in time with the kick (or every beat): the pumping
    /// "side chain" sound.
    #[serde(default)]
    pub duck: crate::dynamics::DuckFx,
    /// Last in the chain: keeps peaks under a ceiling (on the master by default).
    #[serde(default)]
    pub limiter: crate::dynamics::LimiterFx,
}

impl Default for TrackFx {
    fn default() -> Self {
        Self {
            amp: AmpFx::default(),
            eq: EqFx::default(),
            filter: FilterFx {
                on: false,
                kind: FilterKind::Low,
                cutoff: 2000.0,
                resonance: 0.2,
            },
            crush: CrushFx::default(),
            saturate: crate::dynamics::SaturatorFx::default(),
            ott: crate::dynamics::OttFx::default(),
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
            duck: crate::dynamics::DuckFx::default(),
            limiter: crate::dynamics::LimiterFx::default(),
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
    /// The key it is written in.
    #[serde(default)]
    pub key: crate::harmony::SongKey,
    /// Notes painted in the piano roll or played live keep to the key.
    #[serde(default = "default_key_lock")]
    pub key_lock: bool,
    pub clips: Vec<Clip>,
    /// Recordings placed straight on the playlist.
    #[serde(default)]
    pub audio: Vec<crate::audio_clip::AudioClip>,
    pub mixer: Vec<MixTrack>,
    /// Curves on the playlist that move knobs and switches as the song plays.
    #[serde(default)]
    pub automation: Vec<crate::automation::AutomationClip>,
    /// Names given to playlist tracks; a missing or blank one is "Track N".
    #[serde(default)]
    pub track_names: Vec<String>,
    /// Live mode's two decks: their inserts, pads and crossfader.
    #[serde(default)]
    pub live: crate::live_set::LiveSet,
    /// The microphone's pitch corrector, vocoder and routing.
    #[serde(default)]
    pub voice: crate::singing::VoiceSettings,
    /// The guitar amp's level, gate and routing.
    #[serde(default)]
    pub guitar: crate::guitar::GuitarSettings,
}
