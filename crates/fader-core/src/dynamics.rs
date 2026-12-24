//! Settings for the mixer's level effects: the ducker that pumps a track in
//! time with the kick, and the limiter that keeps peaks under a ceiling.

use serde::{Deserialize, Serialize};

pub const DUCK_MIN_RELEASE: f32 = 0.02;
pub const DUCK_MAX_RELEASE: f32 = 1.0;
pub const LIMITER_MAX_GAIN_DB: f32 = 24.0;
pub const LIMITER_MIN_CEILING_DB: f32 = -12.0;
pub const LIMITER_MIN_RELEASE: f32 = 0.01;
pub const LIMITER_MAX_RELEASE: f32 = 1.0;

/// Turns a track down each time its trigger sounds, then lets it back up.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DuckFx {
    pub on: bool,
    /// The rack channel whose notes trigger the dip (usually the kick); with
    /// none, it dips on every beat while the song plays.
    #[serde(default)]
    pub source: Option<usize>,
    /// How far down it goes: 0 (not at all) to 1 (silent).
    pub depth: f32,
    /// Seconds to come back up.
    pub release: f32,
    /// 0 comes back up evenly; towards 1 it stays down longer, then
    /// swells back quickly.
    pub shape: f32,
}

impl Default for DuckFx {
    fn default() -> Self {
        Self {
            on: false,
            source: None,
            depth: 0.8,
            release: 0.25,
            shape: 0.5,
        }
    }
}

impl DuckFx {
    /// How much quieter the track is `seconds` after a trigger, as a gain:
    /// `1 - depth` at the trigger, back to 1 after `release`.
    pub fn gain_after(&self, seconds: f32) -> f32 {
        let release = self.release.max(DUCK_MIN_RELEASE);
        let x = (seconds / release).clamp(0.0, 1.0);
        let power = 1.0 + 3.0 * self.shape.clamp(0.0, 1.0);
        1.0 - self.depth.clamp(0.0, 1.0) * (1.0 - x.powf(power))
    }

    /// Keeps the trigger pointing at the same channel when the rack changes:
    /// `index` was removed, or (with `inserted`) a channel was put there.
    pub fn channel_moved(&mut self, index: usize, inserted: bool) {
        let Some(source) = self.source else {
            return;
        };
        self.source = if inserted {
            Some(if source >= index { source + 1 } else { source })
        } else if source == index {
            None
        } else if source > index {
            Some(source - 1)
        } else {
            Some(source)
        };
    }

    pub fn sanitize(&mut self, channels: usize) {
        self.source = self.source.filter(|&c| c < channels);
        self.depth = finite_or(self.depth, 0.8).clamp(0.0, 1.0);
        self.release = finite_or(self.release, 0.25).clamp(DUCK_MIN_RELEASE, DUCK_MAX_RELEASE);
        self.shape = finite_or(self.shape, 0.5).clamp(0.0, 1.0);
    }
}

/// A look-ahead brickwall limiter.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LimiterFx {
    pub on: bool,
    /// Boost before limiting, in dB, to make the track louder.
    pub gain_db: f32,
    /// The level peaks never go over, in dB below full scale.
    pub ceiling_db: f32,
    /// Seconds to recover after a peak.
    pub release: f32,
}

impl Default for LimiterFx {
    fn default() -> Self {
        Self {
            on: false,
            gain_db: 0.0,
            ceiling_db: -0.3,
            release: 0.12,
        }
    }
}

impl LimiterFx {
    /// The limiter a new project's master starts with.
    pub fn master() -> Self {
        Self {
            on: true,
            ..Self::default()
        }
    }

    pub fn sanitize(&mut self) {
        self.gain_db = finite_or(self.gain_db, 0.0).clamp(0.0, LIMITER_MAX_GAIN_DB);
        self.ceiling_db = finite_or(self.ceiling_db, -0.3).clamp(LIMITER_MIN_CEILING_DB, 0.0);
        self.release =
            finite_or(self.release, 0.12).clamp(LIMITER_MIN_RELEASE, LIMITER_MAX_RELEASE);
    }
}

pub const SATURATE_MAX_DRIVE_DB: f32 = 36.0;
pub const SATURATE_MIN_LEVEL_DB: f32 = -24.0;
pub const SATURATE_MAX_LEVEL_DB: f32 = 6.0;

/// How a saturator bends the sound.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SaturatorKind {
    /// Rounds peaks off smoothly, like tape or a valve.
    #[default]
    Warm,
    /// Cuts peaks off flat.
    Hard,
    /// Folds peaks back on themselves, for metallic growls.
    Fold,
}

impl SaturatorKind {
    pub const ALL: [SaturatorKind; 3] = [
        SaturatorKind::Warm,
        SaturatorKind::Hard,
        SaturatorKind::Fold,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SaturatorKind::Warm => "Warm",
            SaturatorKind::Hard => "Hard",
            SaturatorKind::Fold => "Fold",
        }
    }
}

/// Adds harmonics by driving the sound into a curve.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SaturatorFx {
    pub on: bool,
    pub kind: SaturatorKind,
    /// Boost into the curve, in dB.
    pub drive_db: f32,
    /// Level of the driven sound, in dB.
    pub level_db: f32,
    /// 0 (dry) to 1.
    pub mix: f32,
}

impl Default for SaturatorFx {
    fn default() -> Self {
        Self {
            on: false,
            kind: SaturatorKind::Warm,
            drive_db: 12.0,
            level_db: -6.0,
            mix: 1.0,
        }
    }
}

impl SaturatorFx {
    pub fn sanitize(&mut self) {
        self.drive_db = finite_or(self.drive_db, 12.0).clamp(0.0, SATURATE_MAX_DRIVE_DB);
        self.level_db =
            finite_or(self.level_db, -6.0).clamp(SATURATE_MIN_LEVEL_DB, SATURATE_MAX_LEVEL_DB);
        self.mix = finite_or(self.mix, 1.0).clamp(0.0, 1.0);
    }
}

pub const OTT_MAX_GAIN_DB: f32 = 12.0;
pub const OTT_MIN_TIME: f32 = 0.1;
pub const OTT_MAX_TIME: f32 = 4.0;

/// Three bands, each with its loud parts pushed down and its quiet parts
/// pulled up: the dense, bright "over the top" sound.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OttFx {
    pub on: bool,
    /// 0 (nothing) to 1 (all of it).
    pub depth: f32,
    /// How slowly it follows the sound: 1 is usual, less is faster.
    pub time: f32,
    /// Trim of each band, in dB.
    pub low_db: f32,
    pub mid_db: f32,
    pub high_db: f32,
}

impl Default for OttFx {
    fn default() -> Self {
        Self {
            on: false,
            depth: 0.3,
            time: 1.0,
            low_db: 0.0,
            mid_db: 0.0,
            high_db: 0.0,
        }
    }
}

impl OttFx {
    pub fn sanitize(&mut self) {
        self.depth = finite_or(self.depth, 0.3).clamp(0.0, 1.0);
        self.time = finite_or(self.time, 1.0).clamp(OTT_MIN_TIME, OTT_MAX_TIME);
        for gain in [&mut self.low_db, &mut self.mid_db, &mut self.high_db] {
            *gain = finite_or(*gain, 0.0).clamp(-OTT_MAX_GAIN_DB, OTT_MAX_GAIN_DB);
        }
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
    fn a_duck_starts_down_by_its_depth_and_is_back_up_after_its_release() {
        let duck = DuckFx {
            depth: 0.75,
            release: 0.2,
            ..DuckFx::default()
        };
        assert!((duck.gain_after(0.0) - 0.25).abs() < 1e-6);
        let halfway = duck.gain_after(0.1);
        assert!(halfway > 0.25 && halfway < 1.0, "{halfway}");
        assert_eq!(duck.gain_after(0.2), 1.0);
        assert_eq!(duck.gain_after(5.0), 1.0);
    }

    #[test]
    fn more_shape_stays_down_longer() {
        let even = DuckFx {
            shape: 0.0,
            ..DuckFx::default()
        };
        let held = DuckFx {
            shape: 1.0,
            ..DuckFx::default()
        };
        assert!(held.gain_after(0.1) < even.gain_after(0.1));
    }

    #[test]
    fn the_trigger_follows_its_channel_through_rack_changes() {
        let mut duck = DuckFx {
            source: Some(2),
            ..DuckFx::default()
        };
        duck.channel_moved(0, false);
        assert_eq!(duck.source, Some(1), "a channel above it went");
        duck.channel_moved(1, true);
        assert_eq!(duck.source, Some(2), "a channel was put where it was");
        duck.channel_moved(5, true);
        assert_eq!(duck.source, Some(2), "below it changes nothing");
        duck.channel_moved(2, false);
        assert_eq!(duck.source, None, "its own channel went");
    }

    #[test]
    fn sanitize_drops_a_trigger_that_is_not_there_and_clamps_the_rest() {
        let mut duck = DuckFx {
            source: Some(9),
            depth: f32::NAN,
            release: 50.0,
            ..DuckFx::default()
        };
        duck.sanitize(3);
        assert_eq!(duck.source, None);
        assert_eq!(duck.depth, 0.8);
        assert_eq!(duck.release, DUCK_MAX_RELEASE);
        let mut limiter = LimiterFx {
            gain_db: 99.0,
            ceiling_db: 3.0,
            ..LimiterFx::default()
        };
        limiter.sanitize();
        assert_eq!(limiter.gain_db, LIMITER_MAX_GAIN_DB);
        assert_eq!(limiter.ceiling_db, 0.0);
    }
}
