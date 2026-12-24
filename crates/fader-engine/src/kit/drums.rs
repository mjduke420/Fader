//! Drum one-shots, synthesised the way analogue drum machines make them:
//! swept sines for kicks and toms, filtered noise for snares and claps, and
//! clusters of square waves for the metal of hats, rides and cowbells.

use super::dsp::{decay, frames, mono, time, Noise, Phase, Svf};

/// The six square-wave pitches of an 808-style cymbal, in Hz.
const METAL: [f32; 6] = [205.3, 304.4, 369.6, 522.7, 540.0, 800.0];

/// Renders `seconds` of sound, one frame at a time, from a time in seconds.
fn render(seconds: f32, mut frame: impl FnMut(f32) -> f32) -> Vec<f32> {
    mono(
        &(0..frames(seconds))
            .map(|i| frame(time(i)))
            .collect::<Vec<_>>(),
    )
}

/// The clangorous sum of square waves behind hats, rides and cymbals.
struct Metal {
    phases: [Phase; 6],
}

impl Metal {
    fn new() -> Self {
        Self {
            phases: [Phase::default(); 6],
        }
    }

    fn next(&mut self, scale: f32) -> f32 {
        self.phases
            .iter_mut()
            .zip(METAL)
            .map(|(p, f)| p.square(f * scale))
            .sum::<f32>()
            / 6.0
    }
}

pub fn kick() -> Vec<f32> {
    let mut osc = Phase::default();
    let mut noise = Noise::new(11);
    render(0.55, |t| {
        let freq = 48.0 + 110.0 * decay(t, 0.035);
        let body = osc.sine(freq) * decay(t, 0.3);
        let click = noise.next() * decay(t, 0.002) * 0.4;
        ((body + click) * 1.6).tanh()
    })
}

/// A long, booming 808-style kick that doubles as a bass.
pub fn boom() -> Vec<f32> {
    let mut osc = Phase::default();
    render(1.6, |t| {
        let freq = 42.0 + 55.0 * decay(t, 0.06);
        (osc.sine(freq) * 2.0).tanh() * decay(t, 0.8)
    })
}

pub fn snare() -> Vec<f32> {
    let (mut low, mut high) = (Phase::default(), Phase::default());
    let mut noise = Noise::new(23);
    let mut filter = Svf::default();
    render(0.35, |t| {
        let tone = (low.sine(185.0) * 0.6 + high.sine(330.0) * 0.3) * decay(t, 0.07);
        let rattle = filter.process(noise.next(), 1_800.0, 0.7).high * decay(t, 0.13);
        tone + rattle * 0.8
    })
}

pub fn clap() -> Vec<f32> {
    const BURSTS: [f32; 4] = [0.0, 0.011, 0.022, 0.033];
    let mut noise = Noise::new(37);
    let mut filter = Svf::default();
    render(0.45, |t| {
        let burst = BURSTS
            .iter()
            .filter(|&&b| t >= b)
            .map(|&b| decay(t - b, 0.006))
            .fold(0.0f32, f32::max);
        let tail = if t >= 0.033 {
            decay(t - 0.033, 0.14) * 0.8
        } else {
            0.0
        };
        filter.process(noise.next(), 1_100.0, 1.4).band * burst.max(tail)
    })
}

fn hat(seconds: f32, tau: f32, seed: u32) -> Vec<f32> {
    let mut metal = Metal::new();
    let mut noise = Noise::new(seed);
    let mut filter = Svf::default();
    render(seconds, |t| {
        let raw = metal.next(1.0) * 0.6 + noise.next() * 0.4;
        filter.process(raw, 7_000.0, 0.7).high * decay(t, tau)
    })
}

pub fn closed_hat() -> Vec<f32> {
    hat(0.12, 0.025, 41)
}

pub fn open_hat() -> Vec<f32> {
    hat(0.6, 0.2, 43)
}

pub fn ride() -> Vec<f32> {
    let mut metal = Metal::new();
    let mut ping = Phase::default();
    let mut filter = Svf::default();
    render(1.6, |t| {
        let wash = filter.process(metal.next(1.3), 5_500.0, 0.9).band * decay(t, 0.6);
        wash + ping.sine(3_200.0) * decay(t, 0.3) * 0.1
    })
}

pub fn crash() -> Vec<f32> {
    let mut metal = Metal::new();
    let mut noise = Noise::new(47);
    let mut filter = Svf::default();
    render(2.5, |t| {
        let raw = metal.next(1.7) * 0.5 + noise.next() * 0.5;
        let attack = (t / 0.004).min(1.0);
        filter.process(raw, 4_000.0, 0.7).high * attack * decay(t, 0.9)
    })
}

pub fn rim() -> Vec<f32> {
    let (mut high, mut low) = (Phase::default(), Phase::default());
    let mut noise = Noise::new(53);
    render(0.08, |t| {
        high.sine(1_700.0) * decay(t, 0.008)
            + low.sine(480.0) * decay(t, 0.015) * 0.6
            + noise.next() * decay(t, 0.003) * 0.3
    })
}

fn tom(base: f32) -> Vec<f32> {
    let mut osc = Phase::default();
    let mut noise = Noise::new(59);
    render(0.6, |t| {
        let freq = base * (1.0 + 0.6 * decay(t, 0.05));
        osc.sine(freq) * decay(t, 0.25) + noise.next() * decay(t, 0.01) * 0.1
    })
}

pub fn low_tom() -> Vec<f32> {
    tom(110.0)
}

pub fn high_tom() -> Vec<f32> {
    tom(180.0)
}

pub fn cowbell() -> Vec<f32> {
    let (mut a, mut b) = (Phase::default(), Phase::default());
    let mut filter = Svf::default();
    render(0.4, |t| {
        let raw = a.square(540.0) + b.square(800.0);
        let amp = 0.7 * decay(t, 0.06) + 0.3 * decay(t, 0.3);
        filter.process(raw, 800.0, 1.5).band * amp
    })
}

pub fn shaker() -> Vec<f32> {
    let mut noise = Noise::new(61);
    let mut filter = Svf::default();
    render(0.18, |t| {
        let amp = (t / 0.02).min(1.0) * decay(t, 0.05);
        filter.process(noise.next(), 5_000.0, 0.7).high * amp
    })
}

/// A short, hard kick with a click, for house and drum and bass.
pub fn punch_kick() -> Vec<f32> {
    let mut osc = Phase::default();
    let mut noise = Noise::new(101);
    render(0.32, |t| {
        let freq = 52.0 + 260.0 * decay(t, 0.016) + 40.0 * decay(t, 0.08);
        let body = osc.sine(freq) * decay(t, 0.14);
        let click = noise.next() * decay(t, 0.0015) * 0.5;
        ((body + click) * 2.4).tanh()
    })
}

/// A bright, ringing snare like one from a sampled break.
pub fn break_snare() -> Vec<f32> {
    let (mut low, mut high) = (Phase::default(), Phase::default());
    let mut noise = Noise::new(103);
    let (mut body, mut air) = (Svf::default(), Svf::default());
    render(0.3, |t| {
        let bend = 1.0 + 0.5 * decay(t, 0.012);
        let tone =
            low.sine(215.0 * bend) * decay(t, 0.06) + high.sine(430.0) * decay(t, 0.03) * 0.4;
        let raw = noise.next();
        let rattle = body.process(raw, 2_600.0, 0.8).band * decay(t, 0.05)
            + air.process(raw, 5_000.0, 0.7).high * decay(t, 0.09) * 0.7;
        ((tone + rattle) * 1.7).tanh()
    })
}

/// A dry, snappy snare with a clap on top, for trap.
pub fn trap_snare() -> Vec<f32> {
    let mut tone = Phase::default();
    let mut noise = Noise::new(107);
    let mut filter = Svf::default();
    render(0.28, |t| {
        let burst = if t < 0.012 {
            0.6
        } else {
            decay(t - 0.012, 0.055)
        };
        let snap = filter.process(noise.next(), 2_200.0, 0.9).high * burst;
        let body = tone.sine(240.0 + 160.0 * decay(t, 0.01)) * decay(t, 0.035);
        ((snap + body * 0.7) * 1.4).tanh()
    })
}
