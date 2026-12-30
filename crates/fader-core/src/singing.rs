//! Singing into the microphone: the settings of the pitch corrector and the
//! vocoder, which note a corrected voice is pulled to, and turning a
//! recorded vocal into a pattern of its own.

use crate::model::*;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// The gate's range in dB; at the bottom it never closes.
pub const VOICE_GATE_OFF: f32 = -80.0;
pub const VOICE_GATE_MAX: f32 = -20.0;
pub const VOICE_MAX_LEVEL: f32 = 1.25;
/// Lengths a vocal can be recorded in, in bars.
pub const VOICE_TAKE_BARS: [u32; 4] = [1, 2, 4, 8];
/// How much nearer (in semitones) another note must be before the corrector
/// leaves the one it is on, so a voice between two notes does not flutter.
const NOTE_STICKINESS: f32 = 0.2;

pub const KEY_NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

/// The notes a corrected voice may land on, counted from the key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scale {
    #[default]
    Chromatic,
    Major,
    Minor,
    HarmonicMinor,
    MajorPentatonic,
    MinorPentatonic,
    Blues,
}

impl Scale {
    pub const ALL: [Scale; 7] = [
        Scale::Chromatic,
        Scale::Major,
        Scale::Minor,
        Scale::HarmonicMinor,
        Scale::MajorPentatonic,
        Scale::MinorPentatonic,
        Scale::Blues,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Scale::Chromatic => "Chromatic",
            Scale::Major => "Major",
            Scale::Minor => "Minor",
            Scale::HarmonicMinor => "Harmonic minor",
            Scale::MajorPentatonic => "Major pentatonic",
            Scale::MinorPentatonic => "Minor pentatonic",
            Scale::Blues => "Blues",
        }
    }

    /// Whether a note so many semitones from the key is in the scale.
    pub(crate) fn has(self, from_key: i32) -> bool {
        self.semitones().contains(&from_key.rem_euclid(12))
    }

    fn semitones(self) -> &'static [i32] {
        match self {
            Scale::Chromatic => &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
            Scale::Major => &[0, 2, 4, 5, 7, 9, 11],
            Scale::Minor => &[0, 2, 3, 5, 7, 8, 10],
            Scale::HarmonicMinor => &[0, 2, 3, 5, 7, 8, 11],
            Scale::MajorPentatonic => &[0, 2, 4, 7, 9],
            Scale::MinorPentatonic => &[0, 3, 5, 7, 10],
            Scale::Blues => &[0, 3, 5, 6, 7, 10],
        }
    }
}

/// The pitch corrector.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TuneFx {
    pub on: bool,
    /// The key, 0 (C) to 11 (B).
    pub key: u8,
    pub scale: Scale,
    /// How quickly the voice is pulled onto the note: 0 drifts there and
    /// keeps the singer's own vibrato, 1 snaps (the hard, robotic effect).
    pub speed: f32,
    /// How much of the way to the note it goes, 0 to 1.
    pub amount: f32,
}

impl Default for TuneFx {
    fn default() -> Self {
        Self {
            on: true,
            key: 0,
            scale: Scale::Chromatic,
            speed: 0.75,
            amount: 1.0,
        }
    }
}

impl TuneFx {
    /// Whether a note is in the key and scale.
    pub fn allows(&self, note: i32) -> bool {
        self.scale.has(note - i32::from(self.key))
    }

    /// The note a voice at `pitch` (a MIDI note with a fraction) is pulled
    /// to. `held` is the note it is on already, which it keeps until
    /// another is clearly nearer.
    pub fn target(&self, pitch: f32, held: Option<i32>) -> i32 {
        let middle = pitch.round() as i32;
        // No scale has a gap wider than three semitones.
        let nearest = (middle - 3..=middle + 3)
            .filter(|&note| self.allows(note))
            .min_by(|&a, &b| {
                let distance = |note: i32| (pitch - note as f32).abs();
                distance(a).total_cmp(&distance(b))
            })
            .unwrap_or(middle);
        match held {
            Some(held)
                if self.allows(held)
                    && (pitch - held as f32).abs()
                        < (pitch - nearest as f32).abs() + NOTE_STICKINESS =>
            {
                held
            }
            _ => nearest,
        }
    }
}

/// The vocoder: a synth played from the keyboard, shaped by the voice.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VocoderFx {
    pub on: bool,
    /// The synth's wave: a saw is bright, a square hollow.
    pub wave: Wave,
    /// How much of the voice's own S and T sounds come through, 0 to 1.
    pub clarity: f32,
}

impl Default for VocoderFx {
    fn default() -> Self {
        Self {
            on: false,
            wave: Wave::Saw,
            clarity: 0.4,
        }
    }
}

/// How the microphone sounds and where it goes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceSettings {
    pub tune: TuneFx,
    pub vocoder: VocoderFx,
    /// Quieter than this, in dB, is silence (room noise, headphone spill).
    pub gate: f32,
    /// Linear gain, 0 to `VOICE_MAX_LEVEL`.
    pub level: f32,
    /// The mixer track the voice plays through, for its effects.
    pub mixer_track: usize,
    /// How many bars a recorded vocal is.
    pub take_bars: u32,
}

impl Default for VoiceSettings {
    fn default() -> Self {
        Self {
            tune: TuneFx::default(),
            vocoder: VocoderFx::default(),
            gate: -55.0,
            level: 0.8,
            mixer_track: 0,
            take_bars: 4,
        }
    }
}

impl VoiceSettings {
    /// Makes loaded settings safe to use.
    pub fn sanitize(&mut self, mixer_tracks: usize) {
        let default = VoiceSettings::default();
        let fix = |value: &mut f32, lo: f32, hi: f32, fallback: f32| {
            *value = if value.is_finite() {
                value.clamp(lo, hi)
            } else {
                fallback
            };
        };
        fix(&mut self.tune.speed, 0.0, 1.0, default.tune.speed);
        fix(&mut self.tune.amount, 0.0, 1.0, default.tune.amount);
        fix(&mut self.vocoder.clarity, 0.0, 1.0, default.vocoder.clarity);
        fix(&mut self.gate, VOICE_GATE_OFF, VOICE_GATE_MAX, default.gate);
        fix(&mut self.level, 0.0, VOICE_MAX_LEVEL, default.level);
        self.tune.key %= 12;
        if self.mixer_track >= mixer_tracks {
            self.mixer_track = 0;
        }
        if !VOICE_TAKE_BARS.contains(&self.take_bars) {
            self.take_bars = default.take_bars;
        }
    }
}

/// Where a recorded vocal goes besides its own pattern.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VocalPlace {
    /// Only the pattern list.
    Pattern,
    /// The playlist, from this bar: where in the song it was sung.
    Song { bar: u32 },
    /// The first free pad in live mode.
    Live,
}

/// What adding a vocal made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AddedVocal {
    pub pattern: usize,
    pub channel: usize,
    /// The deck and pad it was put on.
    pub pad: Option<(usize, usize)>,
    /// The playlist track it was put on.
    pub track: Option<usize>,
}

impl Project {
    /// Makes a recorded vocal a new pattern: a channel that plays the file,
    /// at the level and through the mixer track it was sung at, and a
    /// pattern as long as the take with that one note in it. `None` when
    /// the project has no room left.
    pub fn add_vocal(
        &mut self,
        name: &str,
        path: PathBuf,
        bars: u32,
        place: VocalPlace,
    ) -> Option<AddedVocal> {
        let (level, track) = (self.voice.level, self.voice.mixer_track);
        self.add_take(name, path, bars, place, level, track)
    }

    /// The same for any take, at a given level and through a given track.
    pub(crate) fn add_take(
        &mut self,
        name: &str,
        path: PathBuf,
        bars: u32,
        place: VocalPlace,
        level: f32,
        mixer_track: usize,
    ) -> Option<AddedVocal> {
        if self.channels.len() >= MAX_CHANNELS || self.patterns.len() >= MAX_PATTERNS {
            return None;
        }
        let mut channel = Channel::sampler(name, Some(path));
        if let Instrument::Sampler(params) = &mut channel.instrument {
            // Not a one-shot, so stopping the deck or the song stops it too.
            params.one_shot = false;
            // Sung in time with the song, so it stays so if the tempo changes.
            params.follow_bpm = self.bpm;
        }
        channel.volume = level;
        channel.mixer_track = mixer_track;
        let channel = self.add_channel(channel);
        let mut pattern = Pattern::new(name);
        pattern.bars = bars.clamp(1, MAX_PATTERN_BARS);
        let len = pattern.ticks();
        pattern.notes_mut(channel).push(Note {
            start: 0,
            len,
            pitch: ROOT_NOTE,
            // Full velocity is unity gain, so it plays back as it was sung.
            vel: 127,
            pan: 0.0,
            slide: false,
        });
        let bars = pattern.bars;
        self.patterns.push(pattern);
        let pattern = self.patterns.len() - 1;
        let mut added = AddedVocal {
            pattern,
            channel,
            pad: None,
            track: None,
        };
        match place {
            VocalPlace::Pattern => {}
            VocalPlace::Song { bar } => {
                added.track = (0..PLAYLIST_TRACKS)
                    .find(|&t| self.track_free(t, bar, bars))
                    .filter(|_| self.clips.len() < MAX_CLIPS);
                if let Some(track) = added.track {
                    self.clips.push(Clip {
                        pattern,
                        track,
                        bar,
                    });
                }
            }
            VocalPlace::Live => {
                // Deck B first: the beat is usually on deck A.
                added.pad = (0..self.live.decks.len()).rev().find_map(|deck| {
                    let pads = &self.live.decks[deck].pads;
                    Some((deck, pads.iter().position(Option::is_none)?))
                });
                if let Some((deck, pad)) = added.pad {
                    self.live.decks[deck].pads[pad] = Some(pattern);
                }
            }
        }
        Some(added)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tune(key: u8, scale: Scale) -> TuneFx {
        TuneFx {
            key,
            scale,
            ..TuneFx::default()
        }
    }

    #[test]
    fn a_voice_is_pulled_to_the_nearest_note_of_the_scale() {
        let c_major = tune(0, Scale::Major);
        assert_eq!(c_major.target(60.4, None), 60);
        assert_eq!(c_major.target(61.2, None), 62, "C# is not in C major");
        let a_minor = tune(9, Scale::MinorPentatonic);
        assert_eq!(a_minor.target(58.6, None), 60, "A C D E G only");
        assert_eq!(tune(0, Scale::Chromatic).target(61.2, None), 61);
    }

    #[test]
    fn a_voice_between_two_notes_stays_on_the_one_it_was_on() {
        let t = tune(0, Scale::Chromatic);
        assert_eq!(t.target(60.55, Some(60)), 60);
        assert_eq!(t.target(60.45, Some(61)), 61);
        assert_eq!(t.target(60.8, Some(60)), 61, "clearly the next note");
        // A held note that is no longer in the scale is let go.
        assert_eq!(tune(0, Scale::Major).target(61.1, Some(61)), 62);
    }

    #[test]
    fn every_scale_and_key_always_has_a_note_to_go_to() {
        for scale in Scale::ALL {
            for key in 0..12 {
                let t = tune(key, scale);
                for step in 0..240 {
                    let pitch = 40.0 + step as f32 * 0.1;
                    let note = t.target(pitch, None);
                    assert!(t.allows(note), "{scale:?} in {key} gave {note}");
                    assert!((pitch - note as f32).abs() <= 2.0);
                }
            }
        }
    }

    #[test]
    fn projects_saved_before_the_voice_existed_load_with_the_defaults() {
        let mut json = serde_json::to_value(Project::new()).unwrap();
        json.as_object_mut().unwrap().remove("voice");
        let back = Project::from_json(&json.to_string()).unwrap();
        assert_eq!(back.voice, VoiceSettings::default());
        assert!(!back.voice.vocoder.on);
    }

    #[test]
    fn voice_settings_survive_saving_and_bad_ones_are_fixed() {
        let mut p = Project::new();
        p.voice.tune.scale = Scale::Blues;
        p.voice.vocoder.on = true;
        let back = Project::from_json(&p.to_json().unwrap()).unwrap();
        assert_eq!(back.voice, p.voice);
        p.voice.level = f32::NAN;
        p.voice.gate = 40.0;
        p.voice.tune.key = 14;
        p.voice.mixer_track = 500;
        p.voice.take_bars = 3;
        p.sanitize();
        assert_eq!(p.voice.level, VoiceSettings::default().level);
        assert_eq!(p.voice.gate, VOICE_GATE_MAX);
        assert_eq!(p.voice.tune.key, 2);
        assert_eq!((p.voice.mixer_track, p.voice.take_bars), (0, 4));
    }

    fn sung(p: &mut Project, place: VocalPlace) -> AddedVocal {
        p.add_vocal("Vocal 001", "/v.wav".into(), 2, place).unwrap()
    }

    #[test]
    fn a_vocal_becomes_a_pattern_with_one_note_the_length_of_the_take() {
        let mut p = Project::new();
        p.voice.mixer_track = 3;
        p.voice.level = 0.6;
        let added = sung(&mut p, VocalPlace::Pattern);
        let pattern = &p.patterns[added.pattern];
        assert_eq!((pattern.name.as_str(), pattern.bars), ("Vocal 001", 2));
        let notes = pattern.notes(added.channel);
        assert_eq!(notes.len(), 1);
        assert_eq!((notes[0].start, notes[0].len), (0, 2 * TICKS_PER_BAR));
        let channel = &p.channels[added.channel];
        assert_eq!((channel.mixer_track, channel.volume), (3, 0.6));
        assert!(p.clips.is_empty());
        let mut checked = p.clone();
        checked.sanitize();
        assert_eq!(checked, p, "nothing sanitize has to change");
    }

    #[test]
    fn a_vocal_sung_over_the_song_lands_where_it_was_sung_on_a_free_track() {
        let mut p = Project::new();
        p.clips.push(Clip {
            pattern: 0,
            track: 0,
            bar: 5,
        });
        let added = sung(&mut p, VocalPlace::Song { bar: 4 });
        assert_eq!(added.track, Some(1));
        let clip = p.clips.last().unwrap();
        assert_eq!((clip.pattern, clip.track, clip.bar), (added.pattern, 1, 4));
    }

    #[test]
    fn a_vocal_sung_live_goes_on_the_first_free_pad() {
        let mut p = Project::new();
        p.live.decks[1].pads[0] = Some(0);
        assert_eq!(sung(&mut p, VocalPlace::Live).pad, Some((1, 1)));
        p.live.decks[1].pads.fill(Some(0));
        assert_eq!(sung(&mut p, VocalPlace::Live).pad, Some((0, 0)));
        p.live.decks[0].pads.fill(Some(0));
        let before = p.live.clone();
        assert_eq!(sung(&mut p, VocalPlace::Live).pad, None);
        assert_eq!(p.live, before, "a full deck keeps its pads");
    }
}
