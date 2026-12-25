//! Time-stretching: making a recording longer or shorter without changing its
//! pitch. Overlapping pieces are laid out at the new spacing, each nudged to
//! where it best carries on from the last (WSOLA), so that waves join up.

use crate::{chop, Sample};
use std::ops::{Range, RangeInclusive};

/// Length of a piece: a few cycles of a low voice, short enough for drums.
const PIECE_SECONDS: f32 = 0.040;
/// How far a piece may be nudged to join up.
const NUDGE_SECONDS: f32 = 0.0125;
/// The first look for a join tries every fourth frame, over every fourth.
const COARSE: usize = 4;
/// Fade from one part of the sound to the next, ending on the attack.
const JOIN_SECONDS: f32 = 0.004;
/// How readily a rise in level counts as an attack; see [`chop::onsets`].
const ATTACKS: f32 = 0.6;
/// Closer than this to its own length, a recording is left alone.
const SAME: f64 = 1e-4;

impl Sample {
    /// This recording at `ratio` times its length and the same pitch.
    pub fn stretched(&self, ratio: f64) -> Sample {
        if (ratio - 1.0).abs() < SAME || self.frames() < 2 {
            return Sample {
                data: self.data.clone(),
                rate: self.rate,
                stretch: 1.0,
            };
        }
        Sample {
            data: stretch(&self.data, self.rate, ratio),
            rate: self.rate,
            stretch: ratio,
        }
    }
}

/// `data` (interleaved stereo) made `ratio` times as long. Cut where each
/// hit or word starts, so attacks are copied whole and land on time, and only
/// what follows them is stretched.
fn stretch(data: &[f32], rate: u32, ratio: f64) -> Vec<f32> {
    let total = data.len() / 2;
    let mono: Vec<f32> = data.chunks_exact(2).map(|f| f[0] + f[1]).collect();
    let join = ((rate as f32 * JOIN_SECONDS) as usize).max(1);
    let length = (total as f64 * ratio).round() as usize;
    let mut starts: Vec<usize> = chop::onsets(data, rate, 0..total, ATTACKS)
        .into_iter()
        .filter(|&at| at > 2 * join)
        // A little before the attack, for the join to fade over.
        .map(|at| at - join)
        .collect();
    starts.insert(0, 0);
    let mut out = vec![0.0f32; length * 2];
    let source = Source {
        data,
        mono: &mono,
        rate: rate as f32,
        ratio,
    };
    let place = |at: usize| ((at as f64 * ratio).round() as usize).min(length);
    for (index, &from) in starts.iter().enumerate() {
        let next = starts.get(index + 1).copied();
        let (at, end) = (place(from), next.map_or(length, place));
        // On past the next part's start, to fade under it.
        let wanted = end - at + if next.is_some() { join } else { 0 };
        let part = source.part(from..next.map_or(total, |n| n + join), wanted);
        for (i, frame) in part.chunks_exact(2).enumerate() {
            let mut gain = 1.0;
            if index > 0 {
                gain *= (i as f32 / join as f32).min(1.0);
            }
            if next.is_some() {
                gain *= ((wanted - i) as f32 / join as f32).min(1.0);
            }
            if let Some(place) = out.get_mut((at + i) * 2..(at + i) * 2 + 2) {
                place[0] += frame[0] * gain;
                place[1] += frame[1] * gain;
            }
        }
    }
    out
}

struct Source<'a> {
    data: &'a [f32],
    mono: &'a [f32],
    rate: f32,
    ratio: f64,
}

impl Source<'_> {
    /// `wanted` frames made from one part of the sound, whose start is
    /// copied as it is.
    fn part(&self, part: Range<usize>, wanted: usize) -> Vec<f32> {
        let hop = ((self.rate * PIECE_SECONDS / 2.0) as usize).max(COARSE);
        let nudge = (self.rate * NUDGE_SECONDS) as usize;
        // The last place a whole piece fits before the next attack.
        let latest = part.end.saturating_sub(2 * hop).max(part.start);
        let mut out = vec![0.0f32; (wanted + 2 * hop) * 2];
        // Rises over one hop and falls over the next, so overlaps add to one.
        let window: Vec<f32> = (0..2 * hop)
            .map(|i| 0.5 - 0.5 * (std::f32::consts::PI * i as f32 / hop as f32).cos())
            .collect();
        let mut from = part.start;
        for piece in 0..=wanted / hop {
            let at = piece * hop;
            if piece > 0 {
                let ideal = part.start + (at as f64 / self.ratio) as usize;
                let near = ideal.saturating_sub(nudge).max(part.start)..=ideal + nudge;
                from = best_join(self.mono, from + hop, ideal, near, hop).min(latest);
            }
            for (i, gain) in window.iter().enumerate() {
                if from + i >= part.end {
                    break;
                }
                // Nothing overlaps the first half of the first piece.
                let gain = if piece == 0 && i < hop { 1.0 } else { *gain };
                for side in 0..2 {
                    out[(at + i) * 2 + side] += self.data[(from + i) * 2 + side] * gain;
                }
            }
        }
        out.truncate(wanted * 2);
        out
    }
}

/// Where in `near` the sound is most like what would have come `next`.
fn best_join(
    mono: &[f32],
    next: usize,
    ideal: usize,
    near: RangeInclusive<usize>,
    len: usize,
) -> usize {
    let last = mono.len().saturating_sub(1);
    let score = |from: usize, step: usize| {
        let (mut product, mut energy) = (0.0f32, 1e-9f32);
        for i in (0..len).step_by(step) {
            let (Some(a), Some(b)) = (mono.get(next + i), mono.get(from + i)) else {
                break;
            };
            product += a * b;
            energy += b * b;
        }
        product / energy.sqrt()
    };
    let best = |range: RangeInclusive<usize>, step: usize, fallback: usize| {
        range
            .step_by(step)
            .map(|from| (from, score(from, step)))
            .fold((fallback, score(fallback, step)), |best, tried| {
                if tried.1 > best.1 {
                    tried
                } else {
                    best
                }
            })
            .0
    };
    let ideal = ideal.min(last);
    let (low, high) = near.into_inner();
    let rough = best(low.min(last)..=high.min(last), COARSE, ideal);
    best(
        rough.saturating_sub(COARSE)..=(rough + COARSE).min(last),
        1,
        rough,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn sample(seconds: f32, wave: impl Fn(f32) -> f32) -> Sample {
        Sample {
            data: (0..(seconds * RATE as f32) as usize)
                .flat_map(|i| {
                    let v = wave(i as f32 / RATE as f32);
                    [v, v * 0.5]
                })
                .collect(),
            rate: RATE,
            stretch: 1.0,
        }
    }

    fn left(s: &Sample) -> Vec<f32> {
        s.data.iter().step_by(2).copied().collect()
    }

    fn pitch(audio: &[f32]) -> f32 {
        let count = audio.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0);
        count.count() as f32 * RATE as f32 / audio.len() as f32
    }

    #[test]
    fn a_tone_changes_length_but_not_pitch_or_level() {
        let tone = sample(1.0, |t| (std::f32::consts::TAU * 220.0 * t).sin() * 0.5);
        for ratio in [0.5, 0.8, 1.25, 2.0] {
            let long = tone.stretched(ratio);
            assert_eq!(long.frames(), (48_000.0 * ratio).round() as usize);
            assert_eq!(long.stretch, ratio);
            let audio = left(&long);
            let middle = &audio[2_000..audio.len() - 4_000];
            let hz = pitch(middle);
            assert!((hz / 220.0 - 1.0).abs() < 0.02, "{ratio}: {hz} Hz");
            // No gaps or bumps: every 10 ms is about as loud as the tone.
            for (at, part) in middle.chunks_exact(480).enumerate() {
                let peak = part.iter().fold(0.0f32, |m, s| m.max(s.abs()));
                assert!((0.35..0.6).contains(&peak), "{ratio} at {at}: {peak}");
            }
            let right = long.data[10_001] / long.data[10_000];
            assert!((right - 0.5).abs() < 1e-3, "the sides stay together");
        }
    }

    #[test]
    fn clicks_land_where_they_should() {
        // A short burst every quarter second.
        let clicks = sample(2.0, |t| {
            let t = t % 0.25;
            (t * 6_000.0).sin() * (-t * 200.0).exp()
        });
        for ratio in [0.75, 1.5] {
            let audio = left(&clicks.stretched(ratio));
            for beat in 1..7 {
                let due = (beat as f64 * 0.25 * ratio * f64::from(RATE)) as usize;
                let around = &audio[due - 2_400..due + 2_400];
                let peak = around.iter().fold(0.0f32, |m, s| m.max(s.abs()));
                assert!(peak > 0.3, "{ratio}: nothing at beat {beat}");
                let first = around.iter().position(|s| s.abs() > peak * 0.5);
                let late = first.unwrap() as f32 / 48.0 - 50.0;
                assert!(late.abs() < 20.0, "{ratio} beat {beat}: {late} ms out");
            }
        }
    }

    #[test]
    fn its_own_length_leaves_it_alone_and_nothing_stays_nothing() {
        let tone = sample(0.1, |t| (t * 999.0).sin());
        assert_eq!(tone.stretched(1.0).data, tone.data);
        let empty = sample(0.0, |_| 0.0);
        assert_eq!(empty.stretched(2.0).frames(), 0);
    }
}
