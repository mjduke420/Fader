//! Small building blocks for rendering the kit's sounds offline.

use std::f32::consts::{PI, TAU};

/// The rate every kit sound is rendered at.
pub const RATE: f32 = 48_000.0;
/// Loudest peak a finished sound is scaled to, leaving a little headroom.
const PEAK: f32 = 0.89;
/// Length of the fade at the end of every sound, so none ends in a click.
const FADE_OUT_SECONDS: f32 = 0.01;

/// Seconds since the start of frame `i`.
pub fn time(i: usize) -> f32 {
    i as f32 / RATE
}

pub fn frames(seconds: f32) -> usize {
    (seconds * RATE) as usize
}

/// Exponential decay with time constant `tau` seconds.
pub fn decay(t: f32, tau: f32) -> f32 {
    (-t / tau).exp()
}

/// The frequency of a MIDI note.
pub fn note_freq(note: u8) -> f32 {
    440.0 * 2f32.powf((f32::from(note) - 69.0) / 12.0)
}

/// A repeatable noise source, so the kit sounds the same on every machine.
pub struct Noise(u32);

impl Noise {
    pub fn new(seed: u32) -> Self {
        Self(seed.max(1))
    }

    /// White noise in -1..1.
    pub fn next(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
}

/// Outputs of one state-variable filter step.
pub struct SvfOut {
    pub low: f32,
    pub band: f32,
    pub high: f32,
}

/// A trapezoidal state-variable filter (Andrew Simper's form).
#[derive(Default)]
pub struct Svf {
    ic1: f32,
    ic2: f32,
}

impl Svf {
    pub fn process(&mut self, x: f32, cutoff: f32, q: f32) -> SvfOut {
        let g = (PI * cutoff.clamp(10.0, RATE * 0.45) / RATE).tan();
        let k = 1.0 / q.max(0.05);
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        let v3 = x - self.ic2;
        let v1 = a1 * self.ic1 + a2 * v3;
        let v2 = self.ic2 + a2 * self.ic1 + a3 * v3;
        self.ic1 = 2.0 * v1 - self.ic1;
        self.ic2 = 2.0 * v2 - self.ic2;
        SvfOut {
            low: v2,
            band: v1,
            high: x - k * v1 - v2,
        }
    }
}

/// An oscillator phase that runs 0..1 once per cycle.
#[derive(Default, Clone, Copy)]
pub struct Phase(f32);

impl Phase {
    /// Moves on by one frame at `freq`; returns the phase before the step
    /// and the step size.
    fn advance(&mut self, freq: f32) -> (f32, f32) {
        let now = self.0;
        let step = freq / RATE;
        self.0 = (self.0 + step).fract();
        (now, step)
    }

    pub fn sine(&mut self, freq: f32) -> f32 {
        let (p, _) = self.advance(freq);
        (p * TAU).sin()
    }

    /// A sawtooth with PolyBLEP corners, which keeps high notes from aliasing.
    pub fn saw(&mut self, freq: f32) -> f32 {
        let (p, step) = self.advance(freq);
        2.0 * p - 1.0 - poly_blep(p, step)
    }

    pub fn square(&mut self, freq: f32) -> f32 {
        let (p, step) = self.advance(freq);
        let raw = if p < 0.5 { 1.0 } else { -1.0 };
        raw + poly_blep(p, step) - poly_blep((p + 0.5).fract(), step)
    }
}

fn poly_blep(p: f32, step: f32) -> f32 {
    if step <= 0.0 {
        0.0
    } else if p < step {
        let t = p / step;
        t + t - t * t - 1.0
    } else if p > 1.0 - step {
        let t = (p - 1.0) / step;
        t * t + t + t + 1.0
    } else {
        0.0
    }
}

fn peak_gain(channels: &[&[f32]]) -> f32 {
    let peak = channels
        .iter()
        .flat_map(|c| c.iter())
        .fold(0.0f32, |m, s| m.max(s.abs()));
    if peak > 0.0 {
        PEAK / peak
    } else {
        1.0
    }
}

/// Scales one channel and fades its last few milliseconds out.
fn finish_channel(samples: &[f32], gain: f32) -> Vec<f32> {
    let fade = frames(FADE_OUT_SECONDS).clamp(1, samples.len().max(1));
    let start = samples.len().saturating_sub(fade);
    samples
        .iter()
        .enumerate()
        .map(|(i, &s)| {
            let tail = if i >= start {
                1.0 - (i - start) as f32 / fade as f32
            } else {
                1.0
            };
            s * gain * tail
        })
        .collect()
}

/// Turns a finished mono sound into normalised interleaved stereo.
pub fn mono(samples: &[f32]) -> Vec<f32> {
    let finished = finish_channel(samples, peak_gain(&[samples]));
    finished.iter().flat_map(|&s| [s, s]).collect()
}

/// Turns finished left and right channels into normalised interleaved stereo.
pub fn stereo(left: &[f32], right: &[f32]) -> Vec<f32> {
    let gain = peak_gain(&[left, right]);
    let left = finish_channel(left, gain);
    let right = finish_channel(right, gain);
    left.iter()
        .zip(&right)
        .flat_map(|(&l, &r)| [l, r])
        .collect()
}
