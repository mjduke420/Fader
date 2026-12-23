//! The pitch corrector. The voice is written into a short loop of memory
//! and read back a little faster or slower, which raises or lowers it. When
//! the reading place runs into the writing place, or falls behind, it jumps
//! by exactly one period of the note, where the wave looks the same, so the
//! jump cannot be heard. That adds only a few milliseconds of delay, which
//! matters to someone singing along.

use super::feed::hermite;
use super::pitch::{note_of, PitchFinder};
use fader_core::TuneFx;

const MEMORY: usize = 8_192;
/// The most the voice is moved, in semitones either way.
const MAX_SHIFT: f32 = 7.0;
/// Seconds a jump is blended over, at most; short notes use half a period.
const BLEND: f32 = 0.004;
/// Seconds the correction takes with the speed at 0.
const SLOWEST: f32 = 0.25;
/// Seconds for the correction to let go when the note stops.
const LET_GO: f32 = 0.05;
/// Readings without a pitch before the note is taken to have ended, so one
/// bad reading does not drop it.
const PATIENCE: u32 = 4;

pub struct Tuner {
    finder: PitchFinder,
    memory: Vec<f32>,
    at: usize,
    /// How far behind the newest sample reading is, in samples.
    behind: f32,
    /// The place being left in a jump, and how much of it is still heard.
    leaving: Option<(f32, f32)>,
    period: f32,
    rate: f32,
    /// The correction now, in semitones, and the reading speed it gives.
    shift: f32,
    ratio: f32,
    target: Option<i32>,
    heard: Option<f32>,
    lost: u32,
}

impl Tuner {
    pub fn new(rate: f32) -> Self {
        Self {
            finder: PitchFinder::new(rate),
            memory: vec![0.0; MEMORY],
            at: 0,
            behind: 4.0,
            leaving: None,
            period: rate / 200.0,
            rate,
            shift: 0.0,
            ratio: 1.0,
            target: None,
            heard: None,
            lost: 0,
        }
    }

    /// The note being sung, as a MIDI note with a fraction, and the note it
    /// is being pulled to.
    pub fn notes(&self) -> (Option<f32>, Option<i32>) {
        (self.heard, self.target)
    }

    /// Seconds the corrector delays the voice by, on average.
    pub fn delay(&self, settings: &TuneFx) -> f32 {
        if settings.on {
            self.period / 2.0 / self.rate
        } else {
            0.0
        }
    }

    /// Corrects `buf` in place. When switched off it still listens, so the
    /// note shows on screen, but leaves the sound alone.
    pub fn process(&mut self, settings: &TuneFx, buf: &mut [f32]) {
        for sample in buf {
            if let Some(reading) = self.finder.push(*sample) {
                self.follow(settings, reading);
            }
            self.at = (self.at + 1) % MEMORY;
            self.memory[self.at] = *sample;
            let shifted = self.read();
            if settings.on {
                *sample = shifted;
            }
        }
    }

    /// Takes a new pitch reading and moves the correction towards it.
    fn follow(&mut self, settings: &TuneFx, reading: Option<f32>) {
        let step = self.finder.interval();
        if let Some(hz) = reading {
            let pitch = note_of(hz);
            let target = settings.target(pitch, self.target);
            self.lost = 0;
            self.heard = Some(pitch);
            self.target = Some(target);
            self.period = self.rate / hz;
            let wanted = ((target as f32 - pitch) * settings.amount).clamp(-MAX_SHIFT, MAX_SHIFT);
            let slow = 1.0 - settings.speed.clamp(0.0, 1.0);
            let time = SLOWEST * slow * slow;
            self.shift += (wanted - self.shift) * towards(step, time);
        } else {
            self.lost += 1;
            if self.lost > PATIENCE {
                self.heard = None;
                self.target = None;
                self.shift -= self.shift * towards(step, LET_GO);
            }
        }
        self.ratio = 2f32.powf(self.shift / 12.0);
    }

    fn read(&mut self) -> f32 {
        let creep = 1.0 - self.ratio;
        self.behind += creep;
        let length = (self.period / 2.0).min(BLEND * self.rate).max(8.0);
        let Some((old, left)) = self.leaving else {
            // Room to keep reading the old place until the blend is over.
            let margin = 3.0 + (self.ratio - 1.0).max(0.0) * (length + 2.0);
            if self.behind < margin {
                self.jump(self.period);
            } else if self.behind > margin + self.period * 1.1 {
                self.jump(-self.period);
            }
            return self.sample(self.behind);
        };
        let old = old + creep;
        let left = left - 1.0 / length;
        self.leaving = (left > 0.0).then_some((old, left));
        let left = left.max(0.0);
        self.sample(old) * left + self.sample(self.behind) * (1.0 - left)
    }

    fn jump(&mut self, by: f32) {
        self.leaving = Some((self.behind, 1.0));
        self.behind = (self.behind + by).max(3.0);
    }

    /// The sound `behind` samples ago, between samples.
    #[inline]
    fn sample(&self, behind: f32) -> f32 {
        let behind = behind.clamp(2.0, (MEMORY - 4) as f32);
        let whole = behind.ceil();
        let base = self.at + MEMORY - whole as usize;
        let near = |k: usize| self.memory[(base + k - 1) % MEMORY];
        hermite(&[near(0), near(1), near(2), near(3)], whole - behind)
    }
}

/// How much of the way to go in `step` seconds to get there in about `time`.
fn towards(step: f32, time: f32) -> f32 {
    if time < step {
        1.0
    } else {
        1.0 - (-step / time).exp()
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_voice::{sing, Vowel};
    use super::*;
    use fader_core::Scale;

    const RATE: f32 = 44_100.0;

    fn hard() -> TuneFx {
        TuneFx {
            speed: 1.0,
            ..TuneFx::default()
        }
    }

    fn correct(settings: &TuneFx, mut audio: Vec<f32>) -> Vec<f32> {
        let mut tuner = Tuner::new(RATE);
        for block in audio.chunks_mut(64) {
            tuner.process(settings, block);
        }
        audio
    }

    /// Pitch readings of the second half of a sound, as MIDI notes.
    fn readings(audio: &[f32]) -> Vec<f32> {
        let mut finder = PitchFinder::new(RATE);
        let all: Vec<f32> = audio
            .iter()
            .filter_map(|&s| finder.push(s))
            .flatten()
            .map(note_of)
            .collect();
        all[all.len() / 2..].to_vec()
    }

    fn hz(note: f32) -> f32 {
        440.0 * 2f32.powf((note - 69.0) / 12.0)
    }

    #[test]
    fn an_off_key_note_comes_out_in_tune() {
        for sung in [45.4, 52.7, 57.35, 64.6, 69.3, 76.65] {
            let audio = correct(&hard(), sing(Vowel::Ah, 0.8, RATE, |_| hz(sung)));
            let notes = readings(&audio);
            let mean = notes.iter().sum::<f32>() / notes.len() as f32;
            assert!(
                (mean - sung.round()).abs() < 0.08,
                "sang {sung}, came out {mean}"
            );
        }
    }

    #[test]
    fn a_scale_pulls_wrong_notes_onto_right_ones() {
        let settings = TuneFx {
            scale: Scale::Major,
            ..hard()
        };
        // C#4 and a bit, in C major: up to D.
        let audio = correct(&settings, sing(Vowel::Ah, 0.8, RATE, |_| hz(61.2)));
        let notes = readings(&audio);
        let mean = notes.iter().sum::<f32>() / notes.len() as f32;
        assert!((mean - 62.0).abs() < 0.08, "came out {mean}");
    }

    #[test]
    fn hard_tuning_flattens_vibrato_and_slow_tuning_keeps_it() {
        let wobble = |t: f32| hz(60.1 + 0.3 * (std::f32::consts::TAU * 5.0 * t).sin());
        let spread = |speed: f32| {
            let settings = TuneFx {
                speed,
                ..TuneFx::default()
            };
            let notes = readings(&correct(&settings, sing(Vowel::Ah, 1.6, RATE, wobble)));
            let (lo, hi) = notes
                .iter()
                .fold((f32::MAX, f32::MIN), |(lo, hi), &n| (lo.min(n), hi.max(n)));
            hi - lo
        };
        let (hard, slow) = (spread(1.0), spread(0.0));
        assert!(slow > 0.4, "slow kept only {slow}");
        assert!(hard < slow * 0.75, "hard left {hard} of {slow}");
    }

    #[test]
    fn the_correction_does_not_click_or_change_the_level() {
        let sung = sing(Vowel::Ah, 0.8, RATE, |_| hz(57.4));
        let steepest = |a: &[f32]| {
            a.windows(2)
                .map(|w| (w[1] - w[0]).abs())
                .fold(0.0f32, f32::max)
        };
        let rms = |a: &[f32]| (a.iter().map(|s| s * s).sum::<f32>() / a.len() as f32).sqrt();
        let half = sung.len() / 2;
        let tuned = correct(&hard(), sung.clone());
        let (before, after) = (&sung[half..], &tuned[half..]);
        assert!(steepest(after) < steepest(before) * 1.3, "a click");
        let change = rms(after) / rms(before);
        assert!((0.9..1.1).contains(&change), "level changed by {change}");
    }

    #[test]
    fn an_in_tune_note_and_a_switched_off_corrector_are_left_alone() {
        let sung = sing(Vowel::Ah, 0.3, RATE, |_| hz(60.3));
        let off = TuneFx {
            on: false,
            ..hard()
        };
        assert_eq!(correct(&off, sung.clone()), sung);
        let none = TuneFx {
            amount: 0.0,
            ..hard()
        };
        let notes = readings(&correct(&none, sung));
        let mean = notes.iter().sum::<f32>() / notes.len() as f32;
        assert!((mean - 60.3).abs() < 0.05, "came out {mean}");
    }

    #[test]
    fn wild_input_never_breaks_it() {
        let mut tuner = Tuner::new(RATE);
        let mut seed = 7u32;
        for block in 0..2_000 {
            let mut buf = [0.0f32; 64];
            for (i, s) in buf.iter_mut().enumerate() {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (seed >> 16) as f32 / 32_768.0 - 1.0;
                // Swaps between noise, a harsh square and silence.
                *s = match block / 50 % 3 {
                    0 => noise,
                    1 if i % 48 < 24 => 1.0,
                    1 => -1.0,
                    _ => 0.0,
                };
            }
            tuner.process(&hard(), &mut buf);
            assert!(buf.iter().all(|s| s.is_finite() && s.abs() < 4.0));
        }
    }
}
