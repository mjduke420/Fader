//! Live mode's decks as a DJ mixer treats them: each note a deck plays goes
//! through its channel and mixer insert as usual, but first passes the
//! deck's filter (low-pass one way, high-pass the other) and gain, and sends
//! some of itself to the deck's own delay and reverb.

use fader_core::TrackFx;

pub const DECKS: usize = 2;
/// Filter positions this close to the middle leave the sound alone.
const FILTER_DEAD_ZONE: f32 = 0.02;
const LOW_PASS_TOP: f32 = 18_000.0;
const LOW_PASS_BOTTOM: f32 = 60.0;
const HIGH_PASS_BOTTOM: f32 = 20.0;
const HIGH_PASS_TOP: f32 = 8_000.0;
const FILTER_Q: f32 = 0.8;

/// How a deck is mixed: set from the app's knobs and crossfader.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeckMix {
    /// Volume times the crossfader, 0 to 1.
    pub gain: f32,
    /// -1 is a low-pass all the way down, 0 no filter, 1 a high-pass all the way up.
    pub filter: f32,
    /// How much goes to the deck's delay and reverb, 0 to 1.
    pub delay: f32,
    pub reverb: f32,
}

impl Default for DeckMix {
    fn default() -> Self {
        Self {
            gain: 1.0,
            filter: 0.0,
            delay: 0.0,
            reverb: 0.0,
        }
    }
}

/// A biquad's coefficients, normalised so `a0` is 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
}

impl Biquad {
    /// The filter a deck's filter knob asks for, or `None` in the middle.
    pub fn for_knob(knob: f32, rate: f32) -> Option<Biquad> {
        let knob = knob.clamp(-1.0, 1.0);
        if knob.abs() < FILTER_DEAD_ZONE {
            return None;
        }
        let high_pass = knob > 0.0;
        let amount = knob.abs();
        let cutoff = if high_pass {
            HIGH_PASS_BOTTOM * (HIGH_PASS_TOP / HIGH_PASS_BOTTOM).powf(amount)
        } else {
            LOW_PASS_TOP * (LOW_PASS_BOTTOM / LOW_PASS_TOP).powf(amount)
        };
        Some(Biquad::new(high_pass, cutoff.min(rate * 0.45), rate))
    }

    /// The usual cookbook low- or high-pass.
    fn new(high_pass: bool, cutoff: f32, rate: f32) -> Biquad {
        let w = std::f32::consts::TAU * cutoff / rate;
        let (sin, cos) = w.sin_cos();
        let alpha = sin / (2.0 * FILTER_Q);
        let a0 = 1.0 + alpha;
        let (b0, b1) = if high_pass {
            ((1.0 + cos) / 2.0, -(1.0 + cos))
        } else {
            ((1.0 - cos) / 2.0, 1.0 - cos)
        };
        Biquad {
            b: [b0 / a0, b1 / a0, b0 / a0],
            a: [-2.0 * cos / a0, (1.0 - alpha) / a0],
        }
    }

    /// Filters interleaved stereo in place; `state` is two values per side.
    pub fn run(&self, state: &mut [f32; 4], buf: &mut [f32]) {
        for frame in buf.chunks_exact_mut(2) {
            for (side, sample) in frame.iter_mut().enumerate() {
                let (z1, z2) = (state[side * 2], state[side * 2 + 1]);
                let x = *sample;
                let y = self.b[0] * x + z1;
                state[side * 2] = self.b[1] * x - self.a[0] * y + z2;
                state[side * 2 + 1] = self.b[2] * x - self.a[1] * y;
                *sample = y;
            }
        }
    }
}

/// The settings of a deck's send effects: one echo, one room, each fully
/// wet and with everything else off.
pub fn send_effects() -> (TrackFx, TrackFx) {
    let mut echo = TrackFx::default();
    echo.amp.on = false;
    echo.eq.on = false;
    echo.filter.on = false;
    echo.crush.on = false;
    echo.reverb.on = false;
    echo.delay.on = true;
    echo.delay.steps = 3;
    echo.delay.feedback = 0.45;
    echo.delay.mix = 1.0;
    let mut room = echo.clone();
    room.delay.on = false;
    room.reverb.on = true;
    room.reverb.size = 0.75;
    room.reverb.damp = 0.4;
    room.reverb.mix = 1.0;
    (echo, room)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    fn sine_level(filter: &Biquad, hz: f32) -> f32 {
        let mut state = [0.0; 4];
        let mut buf: Vec<f32> = (0..9_600)
            .flat_map(|i| {
                let s = (std::f32::consts::TAU * hz * i as f32 / RATE).sin();
                [s, s]
            })
            .collect();
        filter.run(&mut state, &mut buf);
        buf[4_800..].iter().fold(0.0f32, |m, s| m.max(s.abs()))
    }

    #[test]
    fn the_middle_of_the_filter_knob_is_no_filter() {
        assert!(Biquad::for_knob(0.0, RATE).is_none());
        assert!(Biquad::for_knob(0.01, RATE).is_none());
    }

    #[test]
    fn left_cuts_highs_and_right_cuts_lows() {
        let low_pass = Biquad::for_knob(-0.8, RATE).unwrap();
        assert!(sine_level(&low_pass, 100.0) > 0.8);
        assert!(sine_level(&low_pass, 8_000.0) < 0.1);
        let high_pass = Biquad::for_knob(0.8, RATE).unwrap();
        assert!(sine_level(&high_pass, 8_000.0) > 0.8);
        assert!(sine_level(&high_pass, 60.0) < 0.1);
    }

    #[test]
    fn send_effects_are_wet_only_and_one_effect_each() {
        let (echo, room) = send_effects();
        assert!(echo.delay.on && !echo.reverb.on && echo.delay.mix == 1.0);
        assert!(room.reverb.on && !room.delay.on && room.reverb.mix == 1.0);
        assert!(!echo.filter.on && !room.filter.on);
    }
}
