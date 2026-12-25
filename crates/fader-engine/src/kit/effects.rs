//! Build-up sounds: risers into a drop, and what lands on it. The ones that
//! have to end on time are two bars long at [`TEMPO`], and channels that play
//! them follow the song's.

use super::dsp::{decay, frames, stereo, time, Noise, Phase, Svf};
use std::f32::consts::TAU;

pub const TEMPO: f32 = 120.0;
/// Two bars at [`TEMPO`].
const LENGTH: f32 = 4.0;
/// Risers are loudest right at the end, so they need closing off quickly.
const CLOSE_SECONDS: f32 = 0.004;

/// Renders left and right from a time in seconds.
fn render(seconds: f32, mut frame: impl FnMut(f32) -> [f32; 2]) -> Vec<f32> {
    let (left, right): (Vec<f32>, Vec<f32>) = (0..frames(seconds))
        .map(|i| {
            let close = ((seconds - time(i + 1)) / CLOSE_SECONDS).clamp(0.0, 1.0);
            frame(time(i)).map(|s| s * close).into()
        })
        .unzip();
    stereo(&left, &right)
}

/// Noise through a filter that opens as it gets louder.
pub fn riser() -> Vec<f32> {
    let mut noise = [Noise::new(71), Noise::new(73)];
    let mut filter = [Svf::default(), Svf::default()];
    render(LENGTH, |t| {
        let along = t / LENGTH;
        let cutoff = 250.0 * 48f32.powf(along);
        let level = 0.03 + 0.97 * along * along;
        [0, 1].map(|side| filter[side].process(noise[side].next(), cutoff, 2.5).band * level)
    })
}

/// Detuned saws that climb two octaves, with a tremble that speeds up.
pub fn synth_riser() -> Vec<f32> {
    let mut saws = [[Phase::default(); 3]; 2];
    let mut filter = [Svf::default(), Svf::default()];
    let mut tremble = 0.0f32;
    render(LENGTH, |t| {
        let along = t / LENGTH;
        let freq = 110.0 * 4f32.powf(along);
        tremble += (2.0 * 8f32.powf(along)) / super::dsp::RATE;
        let shake = 0.65 + 0.35 * (tremble * TAU).cos();
        let level = (0.05 + 0.95 * along.powf(1.5)) * shake;
        [0, 1].map(|side| {
            let width = if side == 0 { 0.994 } else { 1.006 };
            let detune = [1.0, width, 2.0 * width];
            let voices = saws[side].iter_mut().zip(detune);
            let raw: f32 = voices.map(|(saw, d)| saw.saw(freq * d)).sum();
            filter[side]
                .process(raw, 400.0 * 20f32.powf(along), 0.8)
                .low
                * level
        })
    })
}

/// The riser turned round: air rushing out after a drop.
pub fn downlifter() -> Vec<f32> {
    let mut noise = [Noise::new(79), Noise::new(83)];
    let mut filter = [Svf::default(), Svf::default()];
    render(LENGTH, |t| {
        let left = 1.0 - t / LENGTH;
        let cutoff = 180.0 * 50f32.powf(left);
        let level = (t / 0.01).min(1.0) * left * left;
        [0, 1].map(|side| filter[side].process(noise[side].next(), cutoff, 1.5).band * level)
    })
}

/// A deep hit with a long, dark tail.
pub fn impact() -> Vec<f32> {
    let mut sub = Phase::default();
    let mut noise = [Noise::new(89), Noise::new(97)];
    let mut filter = [Svf::default(), Svf::default()];
    render(3.5, |t| {
        let thump = (sub.sine(38.0 + 90.0 * decay(t, 0.05)) * 1.8).tanh() * decay(t, 0.5);
        let cutoff = 300.0 + 6_000.0 * decay(t, 0.12);
        [0, 1].map(|side| {
            let air = filter[side].process(noise[side].next(), cutoff, 0.7).low;
            thump + air * decay(t, 0.7) * 0.9
        })
    })
}

/// A sine that falls away under a drop.
pub fn sub_drop() -> Vec<f32> {
    let mut sub = Phase::default();
    render(2.5, |t| {
        let freq = 28.0 + 82.0 * decay(t, 0.7);
        let level = (t / 0.005).min(1.0) * (1.0 - t / 2.5);
        [(sub.sine(freq) * 1.5).tanh() * level; 2]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loudness(audio: &[f32]) -> f32 {
        (audio.iter().map(|s| s * s).sum::<f32>() / audio.len() as f32).sqrt()
    }

    #[test]
    fn risers_rise_and_downlifters_fall() {
        for (name, audio, rises) in [
            ("riser", riser(), true),
            ("synth riser", synth_riser(), true),
            ("downlifter", downlifter(), false),
        ] {
            assert_eq!(audio.len(), frames(LENGTH) * 2);
            let quarter = audio.len() / 4;
            let first = loudness(&audio[..quarter]);
            let last = loudness(&audio[quarter * 3..]);
            assert_eq!(last > first * 3.0, rises, "{name}: {first} to {last}");
            assert_eq!(first > last * 3.0, !rises, "{name}: {first} to {last}");
        }
    }
}
