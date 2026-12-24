//! One stage of a trapezoidal state-variable filter, stable at any cutoff.
//! Shared by the synths and the mixer's filter.

use fader_core::FilterKind;

#[derive(Clone, Copy)]
pub struct Svf {
    kind: FilterKind,
    k: f32,
    a1: f32,
    a2: f32,
    a3: f32,
}

impl Svf {
    /// `g` is `tan(pi * cutoff / rate)`; `k` is 2 for no resonance, falling
    /// towards 0 for more.
    #[inline]
    pub fn new(kind: FilterKind, g: f32, k: f32) -> Self {
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        Self {
            kind,
            k,
            a1,
            a2,
            a3: g * a2,
        }
    }

    #[inline]
    pub fn run(self, x: f32, memory: &mut [f32; 2]) -> f32 {
        let v3 = x - memory[1];
        let v1 = self.a1 * memory[0] + self.a2 * v3;
        let v2 = memory[1] + self.a2 * memory[0] + self.a3 * v3;
        memory[0] = 2.0 * v1 - memory[0];
        memory[1] = 2.0 * v2 - memory[1];
        match self.kind {
            FilterKind::Low => v2,
            FilterKind::High => x - self.k * v1 - v2,
            FilterKind::Band => self.k * v1,
            FilterKind::Notch => x - self.k * v1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::{PI, SQRT_2, TAU};

    /// How loud a tone comes out of a filter at 1 kHz, next to going in.
    fn gain(kind: FilterKind, hz: f32) -> f32 {
        let svf = Svf::new(kind, (PI * 1_000.0 / 48_000.0).tan(), SQRT_2);
        let mut memory = [0.0; 2];
        (0..24_000)
            .map(|i| svf.run((TAU * hz * i as f32 / 48_000.0).sin(), &mut memory))
            .skip(12_000)
            .fold(0.0f32, |m, s| m.max(s.abs()))
    }

    #[test]
    fn each_kind_lets_through_what_it_says() {
        let table = [
            (FilterKind::Low, [true, false]),
            (FilterKind::High, [false, true]),
            (FilterKind::Band, [false, false]),
            (FilterKind::Notch, [true, true]),
        ];
        for (kind, passes) in table {
            for (hz, passes) in [50.0, 15_000.0].into_iter().zip(passes) {
                let gain = gain(kind, hz);
                assert_eq!(gain > 0.9, passes, "{kind:?} at {hz} Hz: {gain}");
                assert!(passes || gain < 0.1, "{kind:?} at {hz} Hz: {gain}");
            }
        }
        assert!((gain(FilterKind::Band, 1_000.0) - 1.0).abs() < 0.02);
        assert!(gain(FilterKind::Notch, 1_000.0) < 0.02);
    }
}
