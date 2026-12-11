//! Cutting recordings into samples: taking a region, finding where sounds
//! start, and slicing. All audio here is interleaved stereo, and every
//! function returns new data rather than changing what it is given.

use std::ops::Range;

/// Fade at each end of a cut piece, so it never starts or stops on a click.
const EDGE_FADE_SECONDS: f32 = 0.003;
/// Hop between energy measurements when looking for onsets.
const ONSET_HOP_SECONDS: f32 = 0.01;
/// Shortest gap between two onsets.
const ONSET_MIN_GAP_SECONDS: f32 = 0.08;
/// Quietest level (RMS) that can count as a sound starting.
const ONSET_FLOOR: f32 = 0.01;

fn frames_of(data: &[f32]) -> usize {
    data.len() / 2
}

/// Frames `range` of `data`, clamped to what exists.
pub fn region(data: &[f32], range: Range<usize>) -> Vec<f32> {
    let total = frames_of(data);
    let start = range.start.min(total);
    let end = range.end.clamp(start, total);
    data[start * 2..end * 2].to_vec()
}

/// `data` with a few milliseconds of fade at both ends.
pub fn with_edge_fades(data: &[f32], rate: u32) -> Vec<f32> {
    let total = frames_of(data);
    let fade = ((rate as f32 * EDGE_FADE_SECONDS) as usize).clamp(1, (total / 2).max(1));
    data.chunks_exact(2)
        .enumerate()
        .flat_map(|(i, frame)| {
            let from_end = total - 1 - i;
            let gain = (i.min(from_end) as f32 / fade as f32).min(1.0);
            [frame[0] * gain, frame[1] * gain]
        })
        .collect()
}

/// `data` scaled so its loudest sample reaches `peak`. Silence stays silent.
pub fn normalized(data: &[f32], peak: f32) -> Vec<f32> {
    let loudest = data.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    if loudest <= f32::EPSILON {
        return data.to_vec();
    }
    let gain = peak / loudest;
    data.iter().map(|s| s * gain).collect()
}

/// `range` shrunk to where the sound is louder than `threshold`.
pub fn trimmed(data: &[f32], range: Range<usize>, threshold: f32) -> Range<usize> {
    let end = range.end.min(frames_of(data));
    let start = range.start.min(end);
    let loud = |i: &usize| data[i * 2].abs().max(data[i * 2 + 1].abs()) > threshold;
    match ((start..end).find(loud), (start..end).rev().find(loud)) {
        (Some(first), Some(last)) => first..last + 1,
        _ => start..start,
    }
}

/// `range` cut into `count` pieces of equal length.
pub fn equal_slices(range: Range<usize>, count: usize) -> Vec<Range<usize>> {
    let count = count.max(1);
    let length = range.end.saturating_sub(range.start);
    (0..count)
        .map(|i| range.start + length * i / count..range.start + length * (i + 1) / count)
        .filter(|piece| !piece.is_empty())
        .collect()
}

/// Pieces of `range` that run from each cut point to the next.
pub fn slices_at(cuts: &[usize], range: Range<usize>) -> Vec<Range<usize>> {
    let mut points: Vec<usize> = cuts.iter().copied().filter(|c| range.contains(c)).collect();
    points.sort_unstable();
    points.dedup();
    if points.first() != Some(&range.start) {
        points.insert(0, range.start);
    }
    points.push(range.end);
    points
        .windows(2)
        .map(|w| w[0]..w[1])
        .filter(|piece| !piece.is_empty())
        .collect()
}

/// Frames in `range` where a new sound starts: a word, a hit, a note.
/// `sensitivity` runs from 0 (only big jumps) to 1 (every small rise).
pub fn onsets(data: &[f32], rate: u32, range: Range<usize>, sensitivity: f32) -> Vec<usize> {
    let hop = ((rate as f32 * ONSET_HOP_SECONDS) as usize).max(1);
    let min_gap = (rate as f32 * ONSET_MIN_GAP_SECONDS) as usize;
    let end = range.end.min(frames_of(data));
    let energies: Vec<(usize, f32)> = (range.start.min(end)..end)
        .step_by(hop)
        .map(|at| {
            let stop = (at + hop).min(end);
            let sum: f32 = (at..stop)
                .map(|i| {
                    let mono = (data[i * 2] + data[i * 2 + 1]) * 0.5;
                    mono * mono
                })
                .sum();
            (at, (sum / (stop - at).max(1) as f32).sqrt())
        })
        .collect();
    // A rise of `ratio` times over the level just before counts as a start.
    let ratio = 1.5 + (1.0 - sensitivity.clamp(0.0, 1.0)) * 4.5;
    let mut found: Vec<usize> = Vec::new();
    let mut before = 0.0f32;
    for &(at, level) in &energies {
        let rising = level > ONSET_FLOOR && level > before.max(ONSET_FLOOR * 0.5) * ratio;
        let spaced = found.last().is_none_or(|&last| at - last >= min_gap);
        if rising && spaced {
            found.push(at);
        }
        // Follow the level down slowly, so a sound's own tail is not a start.
        before = if level > before {
            level
        } else {
            before * 0.7 + level * 0.3
        };
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    /// Silence with a burst of tone at each of `starts` (in frames).
    fn bursts(total: usize, starts: &[usize], length: usize) -> Vec<f32> {
        (0..total)
            .flat_map(|i| {
                let on = starts.iter().any(|&s| (s..s + length).contains(&i));
                let v = if on {
                    (i as f32 * 0.05).sin() * 0.5
                } else {
                    0.0
                };
                [v, v]
            })
            .collect()
    }

    #[test]
    fn region_is_clamped_and_copies() {
        let data: Vec<f32> = (0..20).map(|i| i as f32).collect();
        assert_eq!(region(&data, 2..4), vec![4.0, 5.0, 6.0, 7.0]);
        assert_eq!(region(&data, 8..99).len(), 4);
        assert!(region(&data, 50..60).is_empty());
    }

    #[test]
    fn edge_fades_start_and_end_at_silence() {
        let data = vec![1.0; 48_000];
        let faded = with_edge_fades(&data, RATE);
        assert_eq!(faded.len(), data.len());
        assert_eq!((faded[0], faded[faded.len() - 1]), (0.0, 0.0));
        assert_eq!(faded[24_000], 1.0);
    }

    #[test]
    fn normalizing_reaches_the_peak_and_leaves_silence_alone() {
        let louder = normalized(&[0.1, -0.25, 0.2, 0.0], 1.0);
        assert!((louder[1] + 1.0).abs() < 1e-6);
        assert_eq!(normalized(&[0.0; 4], 1.0), vec![0.0; 4]);
    }

    #[test]
    fn trimming_drops_silence_at_both_ends() {
        let data = bursts(10_000, &[3_000], 2_000);
        let kept = trimmed(&data, 0..10_000, 0.01);
        assert!(kept.start >= 3_000 && kept.start < 3_100, "{kept:?}");
        assert!(kept.end <= 5_000 && kept.end > 4_900, "{kept:?}");
        assert!(trimmed(&[0.0; 200], 0..100, 0.01).is_empty());
    }

    #[test]
    fn equal_slices_cover_the_range_without_gaps() {
        let slices = equal_slices(100..1_100, 3);
        assert_eq!(slices.len(), 3);
        assert_eq!(slices[0].start, 100);
        assert_eq!(slices[2].end, 1_100);
        assert!(slices.windows(2).all(|w| w[0].end == w[1].start));
    }

    #[test]
    fn slicing_at_cut_points_ignores_points_outside() {
        let slices = slices_at(&[50, 500, 300, 300, 5_000], 100..1_000);
        assert_eq!(slices, vec![100..300, 300..500, 500..1_000]);
    }

    #[test]
    fn onsets_find_each_burst_once() {
        let starts = [4_800, 24_000, 40_000];
        let data = bursts(48_000, &starts, 4_000);
        let found = onsets(&data, RATE, 0..48_000, 0.5);
        assert_eq!(found.len(), 3, "{found:?}");
        for (got, want) in found.iter().zip(starts) {
            assert!(got.abs_diff(want) <= 480, "{got} vs {want}");
        }
    }

    #[test]
    fn onsets_in_silence_or_steady_tone_are_none_after_the_start() {
        assert!(onsets(&vec![0.0; 96_000], RATE, 0..48_000, 1.0).is_empty());
        let steady = bursts(48_000, &[0], 48_000);
        assert!(onsets(&steady, RATE, 0..48_000, 1.0).len() <= 1);
    }
}
