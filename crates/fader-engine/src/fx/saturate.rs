//! The saturator: drives the sound into a curve. Each output sample is the
//! curve's average between two inputs, not its value at one, which keeps the
//! new harmonics from folding back as harsh tones (antiderivative aliasing
//! suppression).

use fader_core::{SaturatorFx, SaturatorKind};
use std::f64::consts::LN_2;

/// Inputs closer than this use the curve itself: the average would divide by
/// next to nothing.
const CLOSE: f64 = 1e-4;

#[derive(Clone, Copy, Default)]
pub struct SaturatorState {
    last: [f64; 2],
}

fn curve(kind: SaturatorKind, x: f64) -> f64 {
    match kind {
        SaturatorKind::Warm => x.tanh(),
        SaturatorKind::Hard => x.clamp(-1.0, 1.0),
        SaturatorKind::Fold => x.sin(),
    }
}

/// The area under the curve from 0 to `x`.
fn area(kind: SaturatorKind, x: f64) -> f64 {
    let size = x.abs();
    match kind {
        // ln cosh x, in a form that does not overflow.
        SaturatorKind::Warm => size + (-2.0 * size).exp().ln_1p() - LN_2,
        SaturatorKind::Hard if size <= 1.0 => x * x / 2.0,
        SaturatorKind::Hard => size - 0.5,
        SaturatorKind::Fold => 1.0 - x.cos(),
    }
}

impl SaturatorState {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn process(&mut self, fx: &SaturatorFx, buf: &mut [f32]) {
        let gain = |db: f32| 10f64.powf(f64::from(db) / 20.0);
        let (drive, level) = (gain(fx.drive_db), gain(fx.level_db));
        let mix = f64::from(fx.mix);
        for frame in buf.chunks_exact_mut(2) {
            for (sample, last) in frame.iter_mut().zip(&mut self.last) {
                let dry = f64::from(*sample);
                let x = dry * drive;
                let step = x - *last;
                let wet = if step.abs() < CLOSE {
                    curve(fx.kind, (x + *last) / 2.0)
                } else {
                    (area(fx.kind, x) - area(fx.kind, *last)) / step
                };
                *last = x;
                *sample = (dry + (wet * level - dry) * mix) as f32;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    fn run(kind: SaturatorKind, drive_db: f32, hz: f32) -> Vec<f32> {
        let fx = SaturatorFx {
            on: true,
            kind,
            drive_db,
            level_db: 0.0,
            mix: 1.0,
        };
        let mut buf: Vec<f32> = (0..48_000)
            .flat_map(|i| {
                let v = (std::f32::consts::TAU * hz * i as f32 / RATE).sin() * 0.5;
                [v, v]
            })
            .collect();
        SaturatorState::default().process(&fx, &mut buf);
        buf.iter().step_by(2).copied().collect()
    }

    /// The level of one frequency.
    fn tone(audio: &[f32], hz: f32) -> f32 {
        let (mut re, mut im) = (0.0f64, 0.0f64);
        for (i, s) in audio.iter().enumerate() {
            let angle = std::f64::consts::TAU * f64::from(hz) * i as f64 / f64::from(RATE);
            re += f64::from(*s) * angle.cos();
            im += f64::from(*s) * angle.sin();
        }
        ((re * re + im * im).sqrt() * 2.0 / audio.len() as f64) as f32
    }

    #[test]
    fn every_curve_adds_harmonics_and_stays_in_range() {
        for kind in SaturatorKind::ALL {
            let audio = run(kind, 18.0, 200.0);
            let peak = audio.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            assert!(peak <= 1.001, "{kind:?}: {peak}");
            assert!(tone(&audio, 600.0) > 0.05, "{kind:?} adds no third");
        }
        // A quiet sound with no drive passes as it was.
        assert!(tone(&run(SaturatorKind::Hard, 0.0, 200.0), 600.0) < 1e-3);
    }

    #[test]
    fn high_notes_do_not_fold_back_into_low_tones() {
        // The seventh harmonic of 5 kHz, 35 kHz, would come back at 13 kHz.
        let fx = run(SaturatorKind::Hard, 24.0, 5_000.0);
        let plain: Vec<f32> = (0..48_000)
            .map(|i| {
                let v = (std::f32::consts::TAU * 5_000.0 * i as f32 / RATE).sin() * 0.5;
                (v * 15.85).clamp(-1.0, 1.0)
            })
            .collect();
        let (ours, naive) = (tone(&fx, 13_000.0), tone(&plain, 13_000.0));
        assert!(ours < naive * 0.4, "{ours} against {naive}");
    }

    #[test]
    fn no_mix_is_the_dry_sound() {
        let fx = SaturatorFx {
            on: true,
            mix: 0.0,
            ..SaturatorFx::default()
        };
        let mut buf = [0.3, -0.2, 0.1, 0.0];
        SaturatorState::default().process(&fx, &mut buf);
        assert_eq!(buf, [0.3, -0.2, 0.1, 0.0]);
    }
}
