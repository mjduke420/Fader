//! A small one-channel filter, for the voice.

use std::f32::consts::TAU;

/// Keeps the filter's memory out of denormal range.
const ANTI_DENORMAL: f32 = 1e-20;

#[derive(Clone, Copy)]
pub struct Filter {
    b: [f32; 3],
    a: [f32; 2],
    z: [f32; 2],
}

impl Filter {
    pub fn low_pass(hz: f32, q: f32, rate: f32) -> Self {
        Self::build(hz, q, rate, |cos, _| {
            [(1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0]
        })
    }

    pub fn high_pass(hz: f32, q: f32, rate: f32) -> Self {
        Self::build(hz, q, rate, |cos, _| {
            [(1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0]
        })
    }

    /// Lets a band around `hz` through, at unity gain in its middle.
    pub fn band_pass(hz: f32, q: f32, rate: f32) -> Self {
        Self::build(hz, q, rate, |_, alpha| [alpha, 0.0, -alpha])
    }

    /// The usual cookbook filters; `top` gives the numerator from the
    /// cosine and alpha.
    fn build(hz: f32, q: f32, rate: f32, top: impl Fn(f32, f32) -> [f32; 3]) -> Self {
        let (sin, cos) = (TAU * hz.min(rate * 0.45) / rate).sin_cos();
        let alpha = sin / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b: top(cos, alpha).map(|b| b / a0),
            a: [-2.0 * cos / a0, (1.0 - alpha) / a0],
            z: [0.0; 2],
        }
    }

    #[inline]
    pub fn run(&mut self, x: f32) -> f32 {
        let y = self.b[0] * x + self.z[0] + ANTI_DENORMAL;
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}
