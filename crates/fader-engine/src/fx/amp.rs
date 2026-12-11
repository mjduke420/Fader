//! A guitar amp simulator: noise gate, overdrive pedal, two asymmetric
//! preamp stages, a three-band tone stack, a power amp with presence, and a
//! 4x12 cabinet voiced with filters.

use super::{band_coeffs, ANTI_DENORMAL};
use fader_core::{AmpFx, EqBand, EqShape, AMP_GATE_OFF};
use std::f32::consts::PI;

/// How fast the gate opens and closes, in seconds.
const GATE_OPEN: f32 = 0.001;
const GATE_CLOSE: f32 = 0.05;
/// How long the gate's level detector holds a peak, in seconds.
const GATE_DETECT_RELEASE: f32 = 0.02;
/// Preamp gain at the top of the gain knob, in dB.
const MAX_PREAMP_DB: f32 = 46.0;
/// Bias that makes the first stage clip unevenly, like a real tube.
const TUBE_BIAS: f32 = 0.2;

/// Filter coefficients (b0, b1, b2, a1, a2) for a second-order low- or
/// high-pass, from the audio EQ cookbook.
fn pass_coeffs(high: bool, freq: f32, q: f32, rate: f32) -> [f32; 5] {
    let w = 2.0 * PI * freq.clamp(10.0, rate * 0.45) / rate;
    let (sin, cos) = w.sin_cos();
    let alpha = sin / (2.0 * q);
    let a0 = 1.0 + alpha;
    let (b0, b1) = if high {
        ((1.0 + cos) / 2.0, -(1.0 + cos))
    } else {
        ((1.0 - cos) / 2.0, 1.0 - cos)
    };
    [
        b0 / a0,
        b1 / a0,
        b0 / a0,
        -2.0 * cos / a0,
        (1.0 - alpha) / a0,
    ]
}

fn band(shape: EqShape, freq: f32, gain: f32, q: f32, rate: f32) -> [f32; 5] {
    band_coeffs(
        &EqBand {
            shape,
            freq,
            gain,
            q,
        },
        rate,
    )
}

/// One biquad's memory.
#[derive(Clone, Copy, Default)]
struct Biquad([f32; 2]);

impl Biquad {
    #[inline]
    fn run(&mut self, c: &[f32; 5], x: f32) -> f32 {
        let y = c[0] * x + self.0[0];
        self.0[0] = c[1] * x - c[3] * y + self.0[1];
        self.0[1] = c[2] * x - c[4] * y + ANTI_DENORMAL;
        y
    }
}

/// A one-pole filter's memory.
#[derive(Clone, Copy, Default)]
struct OnePole(f32);

impl OnePole {
    #[inline]
    fn low(&mut self, x: f32, coeff: f32) -> f32 {
        self.0 += (x - self.0) * coeff + ANTI_DENORMAL;
        self.0
    }

    #[inline]
    fn high(&mut self, x: f32, coeff: f32) -> f32 {
        x - self.low(x, coeff)
    }
}

fn one_pole(freq: f32, rate: f32) -> f32 {
    1.0 - (-2.0 * PI * freq / rate).exp()
}

/// Filter coefficients worked out once per block from the knobs.
struct Coeffs {
    tight: f32,
    pre_lp: f32,
    dc: f32,
    pedal: [f32; 5],
    tone: [[f32; 5]; 3],
    presence: [f32; 5],
    cab: [[f32; 5]; 4],
}

impl Coeffs {
    fn new(amp: &AmpFx, rate: f32) -> Self {
        Self {
            tight: one_pole(90.0, rate),
            pre_lp: one_pole(6_500.0, rate),
            dc: one_pole(25.0, rate),
            pedal: band(EqShape::Peak, 720.0, amp.boost * 12.0, 0.8, rate),
            tone: [
                band(EqShape::LowShelf, 120.0, amp.bass, 0.7, rate),
                band(EqShape::Peak, 650.0, amp.mid, 0.7, rate),
                band(EqShape::HighShelf, 2_800.0, amp.treble, 0.7, rate),
            ],
            presence: band(EqShape::HighShelf, 4_500.0, amp.presence * 9.0, 0.7, rate),
            cab: [
                pass_coeffs(true, 75.0, 0.7, rate),
                band(EqShape::Peak, 110.0, 3.0, 1.0, rate),
                pass_coeffs(false, 4_800.0, 0.7, rate),
                pass_coeffs(false, 6_500.0, 0.6, rate),
            ],
        }
    }
}

/// The filter memory for one side of the stereo signal.
#[derive(Clone, Copy, Default)]
struct Side {
    tight: OnePole,
    pre_lp: OnePole,
    dc: OnePole,
    pedal: Biquad,
    tone: [Biquad; 3],
    presence: Biquad,
    cab: [Biquad; 4],
}

impl Side {
    #[inline]
    fn run(&mut self, x: f32, amp: &AmpFx, c: &Coeffs, preamp: f32) -> f32 {
        let mut x = self.tight.high(x, c.tight);
        if amp.boost > 0.0 {
            let pushed = self.pedal.run(&c.pedal, x) * (1.0 + amp.boost * 6.0);
            x = pushed.tanh() * 0.7;
        }
        x = self.pre_lp.low(x, c.pre_lp);
        x = (x * preamp * 0.3 + TUBE_BIAS).tanh() - TUBE_BIAS.tanh();
        x = self.dc.high(x, c.dc);
        x = (x * (2.0 + preamp * 0.05)).tanh();
        for (memory, coeffs) in self.tone.iter_mut().zip(&c.tone) {
            x = memory.run(coeffs, x);
        }
        x = (x * 1.2).tanh();
        x = self.presence.run(&c.presence, x);
        if amp.cab {
            for (memory, coeffs) in self.cab.iter_mut().zip(&c.cab) {
                x = memory.run(coeffs, x);
            }
        }
        x
    }
}

#[derive(Default)]
pub struct AmpState {
    detector: f32,
    gate_gain: f32,
    sides: [Side; 2],
}

impl AmpState {
    /// Clears the amp's memory, so it starts clean next time it is used.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn process(&mut self, amp: &AmpFx, rate: f32, buf: &mut [f32]) {
        let coeffs = Coeffs::new(amp, rate);
        let preamp = 10f32.powf(amp.gain.clamp(0.0, 1.0) * MAX_PREAMP_DB / 20.0);
        let level = 10f32.powf(amp.level / 20.0);
        let gate_on = amp.gate > AMP_GATE_OFF;
        let threshold = 10f32.powf(amp.gate / 20.0);
        let detect_fall = (-1.0 / (GATE_DETECT_RELEASE * rate)).exp();
        let open = 1.0 - (-1.0 / (GATE_OPEN * rate)).exp();
        let close = 1.0 - (-1.0 / (GATE_CLOSE * rate)).exp();
        for frame in buf.chunks_exact_mut(2) {
            let gate = if gate_on {
                let input = frame[0].abs().max(frame[1].abs());
                self.detector = input.max(self.detector * detect_fall);
                let (target, speed) = if self.detector > threshold {
                    (1.0, open)
                } else {
                    (0.0, close)
                };
                self.gate_gain += (target - self.gate_gain) * speed;
                self.gate_gain
            } else {
                1.0
            };
            for (sample, side) in frame.iter_mut().zip(&mut self.sides) {
                *sample = side.run(*sample * gate, amp, &coeffs, preamp) * level;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    fn amp(edit: impl FnOnce(&mut AmpFx)) -> AmpFx {
        let mut amp = AmpFx {
            on: true,
            gate: AMP_GATE_OFF,
            level: 0.0,
            ..AmpFx::default()
        };
        edit(&mut amp);
        amp
    }

    fn sine(freq: f32, level: f32, seconds: f32) -> Vec<f32> {
        (0..(seconds * RATE) as usize)
            .flat_map(|i| {
                let v = (2.0 * PI * freq * i as f32 / RATE).sin() * level;
                [v, v]
            })
            .collect()
    }

    fn run(amp: &AmpFx, mut buf: Vec<f32>) -> Vec<f32> {
        AmpState::default().process(amp, RATE, &mut buf);
        buf
    }

    /// RMS of the left side over the second half, after filters settle.
    fn rms(buf: &[f32]) -> f32 {
        let tail: Vec<f32> = buf[buf.len() / 2..].iter().step_by(2).copied().collect();
        (tail.iter().map(|s| s * s).sum::<f32>() / tail.len() as f32).sqrt()
    }

    fn peak(buf: &[f32]) -> f32 {
        buf[buf.len() / 2..]
            .iter()
            .fold(0.0f32, |m, s| m.max(s.abs()))
    }

    #[test]
    fn full_gain_on_a_loud_signal_stays_finite_and_bounded() {
        let out = run(
            &amp(|a| {
                a.gain = 1.0;
                a.boost = 1.0;
                a.bass = 12.0;
                a.treble = 12.0;
                a.presence = 1.0;
                a.level = 12.0;
            }),
            sine(110.0, 1.0, 0.5),
        );
        assert!(out.iter().all(|s| s.is_finite() && s.abs() < 20.0));
    }

    /// Harmonics a clipped wave gains: energy of the differences over the
    /// energy, which rises as the wave gets edgier.
    fn brightness(buf: &[f32]) -> f32 {
        let tail: Vec<f32> = buf[buf.len() / 2..].iter().step_by(2).copied().collect();
        let diff: f32 = tail.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum();
        diff / tail.iter().map(|s| s * s).sum::<f32>().max(1e-12)
    }

    #[test]
    fn more_gain_adds_harmonics() {
        let harmonics = |gain: f32| {
            let out = run(
                &amp(|a| {
                    a.gain = gain;
                    a.cab = false;
                }),
                sine(220.0, 0.3, 0.3),
            );
            brightness(&out)
        };
        let (clean, driven) = (harmonics(0.0), harmonics(1.0));
        assert!(driven > clean * 2.0, "clean {clean}, driven {driven}");
    }

    #[test]
    fn the_cabinet_cuts_fizz_but_keeps_the_body() {
        let through = |freq: f32| {
            let settings = amp(|a| a.gain = 0.0);
            rms(&run(&settings, sine(freq, 0.05, 0.3)))
        };
        let (body, fizz) = (through(500.0), through(10_000.0));
        assert!(fizz < body * 0.1, "body {body}, fizz {fizz}");
    }

    #[test]
    fn the_gate_silences_hiss_and_lets_playing_through() {
        let gated = amp(|a| a.gate = -50.0);
        let hiss = run(&gated, sine(3_000.0, 0.001, 0.3));
        assert!(peak(&hiss) < 1e-4, "hiss got through: {}", peak(&hiss));
        let playing = run(&gated, sine(220.0, 0.3, 0.3));
        assert!(rms(&playing) > 0.05);
    }
}
