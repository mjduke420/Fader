//! Playing a guitar amp or another line input along with the music: how it
//! sounds and where it goes, and turning a recorded take into a pattern.

use crate::model::Project;
use crate::singing::{
    AddedVocal, VocalPlace, VOICE_GATE_MAX, VOICE_GATE_OFF, VOICE_MAX_LEVEL, VOICE_TAKE_BARS,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// How the guitar sounds and where it goes. The amp has already shaped the
/// sound, so nothing here changes it unless it is asked to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GuitarSettings {
    /// Quieter than this, in dB, is silence (hum between phrases).
    pub gate: f32,
    /// Linear gain, 0 to `VOICE_MAX_LEVEL`.
    pub level: f32,
    /// The mixer track the guitar plays through, for its effects.
    pub mixer_track: usize,
    /// How many bars a recorded take is.
    pub take_bars: u32,
}

impl Default for GuitarSettings {
    fn default() -> Self {
        Self {
            // Off, so a ringing note is never cut short.
            gate: VOICE_GATE_OFF,
            level: 0.8,
            mixer_track: 0,
            take_bars: 4,
        }
    }
}

impl GuitarSettings {
    /// Makes loaded settings safe to use.
    pub fn sanitize(&mut self, mixer_tracks: usize) {
        let default = GuitarSettings::default();
        self.gate = if self.gate.is_finite() {
            self.gate.clamp(VOICE_GATE_OFF, VOICE_GATE_MAX)
        } else {
            default.gate
        };
        self.level = if self.level.is_finite() {
            self.level.clamp(0.0, VOICE_MAX_LEVEL)
        } else {
            default.level
        };
        if self.mixer_track >= mixer_tracks {
            self.mixer_track = 0;
        }
        if !VOICE_TAKE_BARS.contains(&self.take_bars) {
            self.take_bars = default.take_bars;
        }
    }
}

impl Project {
    /// Makes a recorded guitar take a new pattern, at the level and through
    /// the mixer track it was played at. `None` when the project is full.
    pub fn add_guitar(
        &mut self,
        name: &str,
        path: PathBuf,
        bars: u32,
        place: VocalPlace,
    ) -> Option<AddedVocal> {
        let (level, track) = (self.guitar.level, self.guitar.mixer_track);
        self.add_take(name, path, bars, place, level, track)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_saved_before_the_guitar_existed_load_with_the_defaults() {
        let mut json = serde_json::to_value(Project::new()).unwrap();
        json.as_object_mut().unwrap().remove("guitar");
        let back = Project::from_json(&json.to_string()).unwrap();
        assert_eq!(back.guitar, GuitarSettings::default());
        assert_eq!(back.guitar.gate, VOICE_GATE_OFF, "notes ring out");
    }

    #[test]
    fn guitar_settings_survive_saving_and_bad_ones_are_fixed() {
        let mut p = Project::new();
        p.guitar.mixer_track = 2;
        p.guitar.take_bars = 8;
        let back = Project::from_json(&p.to_json().unwrap()).unwrap();
        assert_eq!(back.guitar, p.guitar);
        p.guitar = GuitarSettings {
            gate: f32::NAN,
            level: 9.0,
            mixer_track: 500,
            take_bars: 3,
        };
        p.sanitize();
        let fixed = GuitarSettings {
            level: VOICE_MAX_LEVEL,
            ..GuitarSettings::default()
        };
        assert_eq!(p.guitar, fixed);
    }

    #[test]
    fn a_guitar_take_uses_the_guitars_own_level_and_track() {
        let mut p = Project::new();
        p.voice.level = 0.1;
        p.guitar.level = 0.6;
        p.guitar.mixer_track = 3;
        let place = VocalPlace::Song { bar: 4 };
        let added = p
            .add_guitar("Guitar 001", "/g.wav".into(), 2, place)
            .unwrap();
        let channel = &p.channels[added.channel];
        assert_eq!((channel.mixer_track, channel.volume), (3, 0.6));
        assert_eq!(p.patterns[added.pattern].name, "Guitar 001");
        assert_eq!(p.clips.last().map(|c| c.bar), Some(4));
    }
}
