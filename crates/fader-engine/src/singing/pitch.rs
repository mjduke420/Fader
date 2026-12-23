//! Finding the pitch of a sung note as it is sung (the YIN method: the
//! shift at which the sound best matches itself is its period).

use super::filter::Filter;

/// The analysis runs at about this rate, plenty for a voice's fundamental
/// and far cheaper than the full rate.
const ANALYSIS_RATE: f32 = 11_025.0;
/// The lowest and highest notes looked for, in Hz: a low bass to a high
/// soprano.
const LOWEST: f32 = 70.0;
const HIGHEST: f32 = 1_000.0;
/// Seconds of sound compared with itself.
const WINDOW: f32 = 0.022;
/// Seconds between readings.
const EVERY: f32 = 0.005;
/// A shift matching at least this well is a period (0 is a perfect match).
const GOOD_MATCH: f32 = 0.15;
/// The best match of all has to be this good, or there is no pitch.
const FAIR_MATCH: f32 = 0.30;
/// Quieter than this there is nothing to measure.
const SILENCE: f32 = 0.002;
const HISTORY: usize = 1_024;

pub struct PitchFinder {
    smooth: [Filter; 2],
    /// Keep one sample in this many.
    keep_one_in: usize,
    skipped: usize,
    rate: f32,
    history: Vec<f32>,
    at: usize,
    since_reading: usize,
    /// The samples being analysed, in order, and how badly each shift matches.
    line: Vec<f32>,
    mismatch: Vec<f32>,
    window: usize,
    shortest: usize,
    every: usize,
}

impl PitchFinder {
    pub fn new(rate: f32) -> Self {
        let keep_one_in = (rate / ANALYSIS_RATE).round().max(1.0) as usize;
        let slow = rate / keep_one_in as f32;
        // Room for both at any device rate: the history bounds them.
        let longest = ((slow / LOWEST) as usize + 2).min(HISTORY / 2 - 1);
        let window = ((WINDOW * slow) as usize).min(HISTORY / 2);
        Self {
            smooth: [
                Filter::low_pass(1_800.0, 0.54, rate),
                Filter::low_pass(1_800.0, 1.31, rate),
            ],
            keep_one_in,
            skipped: 0,
            rate: slow,
            history: vec![0.0; HISTORY],
            at: 0,
            since_reading: 0,
            line: vec![0.0; window + longest],
            mismatch: vec![1.0; longest],
            window,
            shortest: ((slow / HIGHEST) as usize).max(2),
            every: ((EVERY * slow) as usize).max(1),
        }
    }

    /// Seconds between readings.
    pub fn interval(&self) -> f32 {
        self.every as f32 / self.rate
    }

    /// Takes one sample. Every few milliseconds it gives a reading: the
    /// pitch in Hz, or `None` inside when the sound has none (silence, a
    /// breath, an S).
    #[inline]
    pub fn push(&mut self, sample: f32) -> Option<Option<f32>> {
        let first = self.smooth[0].run(sample);
        let smoothed = self.smooth[1].run(first);
        self.skipped += 1;
        if self.skipped < self.keep_one_in {
            return None;
        }
        self.skipped = 0;
        self.history[self.at] = smoothed;
        self.at = (self.at + 1) % HISTORY;
        self.since_reading += 1;
        if self.since_reading < self.every {
            return None;
        }
        self.since_reading = 0;
        Some(self.measure())
    }

    fn measure(&mut self) -> Option<f32> {
        let start = self.at + HISTORY - self.line.len();
        for (k, sample) in self.line.iter_mut().enumerate() {
            *sample = self.history[(start + k) % HISTORY];
        }
        let power = self.line.iter().map(|s| s * s).sum::<f32>() / self.line.len() as f32;
        if power < SILENCE * SILENCE {
            return None;
        }
        // Each shift's difference against the average of the shorter ones,
        // so that no shift at all does not count as the best match.
        let mut total = 0.0;
        self.mismatch[0] = 1.0;
        for shift in 1..self.mismatch.len() {
            let difference: f32 = self.line[..self.window]
                .iter()
                .zip(&self.line[shift..])
                .map(|(a, b)| (a - b) * (a - b))
                .sum();
            total += difference;
            self.mismatch[shift] = if total > 0.0 {
                difference * shift as f32 / total
            } else {
                1.0
            };
        }
        let period = self.period()?;
        Some(self.rate / period)
    }

    /// The period in analysis samples, with a fraction.
    fn period(&self) -> Option<f32> {
        let m = &self.mismatch;
        let last = m.len() - 1;
        // The first good match, not the best: twice the period matches as
        // well, and is the octave below.
        let good = (self.shortest..last).find(|&k| m[k] < GOOD_MATCH);
        let near = match good {
            Some(k) => self.downhill(k),
            None => {
                let best = (self.shortest..last).min_by(|&a, &b| m[a].total_cmp(&m[b]))?;
                if m[best] > FAIR_MATCH {
                    return None;
                }
                best
            }
        };
        let period = self.between_samples(near);
        // A high note's period is only a few samples, so measure several of
        // them together and divide.
        let times = ((last - 2) as f32 / period).floor().min(4.0);
        if times < 2.0 {
            return Some(period);
        }
        let far = (period * times).round() as usize;
        let reach = (near / 3).max(1);
        let far = (far.saturating_sub(reach)..=(far + reach).min(last - 1))
            .min_by(|&a, &b| m[a].total_cmp(&m[b]))?;
        let refined = self.between_samples(far) / times;
        // Only if it agrees: a voice on the move may not match that far back.
        let agrees = m[far] < FAIR_MATCH && (refined / period - 1.0).abs() < 0.04;
        Some(if agrees { refined } else { period })
    }

    fn downhill(&self, mut k: usize) -> usize {
        while k + 1 < self.mismatch.len() && self.mismatch[k + 1] < self.mismatch[k] {
            k += 1;
        }
        k
    }

    /// The bottom of the dip around `k`, between samples.
    fn between_samples(&self, k: usize) -> f32 {
        let (Some(&a), Some(&b), Some(&c)) = (
            self.mismatch.get(k.wrapping_sub(1)),
            self.mismatch.get(k),
            self.mismatch.get(k + 1),
        ) else {
            return k as f32;
        };
        let bend = a - 2.0 * b + c;
        if bend <= 1e-9 {
            return k as f32;
        }
        k as f32 + (0.5 * (a - c) / bend).clamp(-0.5, 0.5)
    }
}

/// A frequency as a MIDI note number with a fraction.
pub fn note_of(hz: f32) -> f32 {
    69.0 + 12.0 * (hz / 440.0).log2()
}

#[cfg(test)]
mod tests {
    use super::super::test_voice::{sing, Vowel};
    use super::*;

    const RATE: f32 = 44_100.0;

    /// The middle reading over the second half of a sound.
    fn pitch_of(audio: &[f32]) -> Option<f32> {
        let mut finder = PitchFinder::new(RATE);
        let mut found: Vec<Option<f32>> = audio.iter().filter_map(|&s| finder.push(s)).collect();
        let mut later = found.split_off(found.len() / 2);
        later.sort_by(|a, b| a.unwrap_or(0.0).total_cmp(&b.unwrap_or(0.0)));
        later[later.len() / 2]
    }

    #[test]
    fn sung_notes_are_found_within_a_few_cents_across_the_range() {
        for hz in [82.4, 110.0, 146.8, 233.1, 311.1, 440.0, 622.3, 880.0] {
            for vowel in [Vowel::Ah, Vowel::Ee] {
                let audio = sing(vowel, 0.5, RATE, |_| hz);
                let found = pitch_of(&audio).unwrap_or_else(|| panic!("nothing at {hz} Hz"));
                let cents = (note_of(found) - note_of(hz)) * 100.0;
                assert!(
                    cents.abs() < 8.0,
                    "{vowel:?} at {hz} Hz read {found} Hz, {cents} cents out"
                );
            }
        }
    }

    #[test]
    fn hiss_and_silence_have_no_pitch() {
        assert_eq!(pitch_of(&[0.0; 22_050]), None);
        let mut seed = 1u32;
        let hiss: Vec<f32> = (0..22_050)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 16) as f32 / 65_536.0 - 0.5
            })
            .collect();
        assert_eq!(pitch_of(&hiss), None);
    }
}
