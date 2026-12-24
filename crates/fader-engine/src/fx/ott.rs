//! OTT: three bands, each with its loud parts pushed down and its quiet parts
//! pulled up.

use crate::svf::Svf;
use fader_core::{FilterKind, OttFx};
use std::f32::consts::{PI, SQRT_2};

/// Where the bands meet, in Hz.
const LOW_MID: f32 = 120.0;
const MID_HIGH: f32 = 2_500.0;
/// The band's level sits between these, in dB: over the top one it is turned
/// down, under the bottom one up.
const LOUD: [f32; 3] = [-33.8, -30.2, -35.5];
const QUIET: [f32; 3] = [-40.8, -41.8, -40.8];
/// What is left of each dB over, and how much of each dB under is made up.
const OVER: f32 = 0.02;
const UNDER: f32 = 0.76;
/// Turned up after, in dB, to about the level that came in.
const MAKEUP: [f32; 3] = [17.0, 13.0, 17.0];
const MAX_LIFT: f32 = 30.0;
/// Under this, sound is left to fade away: only hiss is down there.
const HUSH: f32 = -75.0;
const HUSH_RANGE: f32 = 15.0;
const ATTACK: [f32; 3] = [0.048, 0.022, 0.0135];
const RELEASE: [f32; 3] = [0.28, 0.28, 0.13];

/// Splits a sound in two that add back up to it (Linkwitz-Riley, 24 dB).
#[derive(Clone, Copy, Default)]
struct Split {
    memory: [[f32; 2]; 4],
}

impl Split {
    #[inline]
    fn run(&mut self, x: f32, [low, high]: [Svf; 2]) -> (f32, f32) {
        let [a, b, c, d] = &mut self.memory;
        (low.run(low.run(x, a), b), high.run(high.run(x, c), d))
    }
}

pub struct OttState {
    /// Per side: the lower split, the upper, and the upper again for the low
    /// band, which must be delayed as the others are to add up.
    splits: [[Split; 3]; 2],
    /// The level each band is heard at, as an amplitude.
    level: [f32; 3],
}

impl OttState {
    pub fn new() -> Self {
        Self {
            splits: [[Split::default(); 3]; 2],
            level: [0.0; 3],
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    pub fn process(&mut self, ott: &OttFx, rate: f32, buf: &mut [f32]) {
        let split = |hz: f32| {
            let g = (PI * hz.min(rate * 0.45) / rate).tan();
            [FilterKind::Low, FilterKind::High].map(|kind| Svf::new(kind, g, SQRT_2))
        };
        let (lower, upper) = (split(LOW_MID), split(MID_HIGH));
        let time = ott.time.max(0.01);
        let follow = |seconds: f32| 1.0 - (-1.0 / (seconds * time * rate)).exp();
        let (attack, release) = (ATTACK.map(follow), RELEASE.map(follow));
        let trim = [ott.low_db, ott.mid_db, ott.high_db];
        for frame in buf.chunks_exact_mut(2) {
            let mut bands = [[0.0f32; 2]; 3];
            for side in 0..2 {
                let [first, second, delay] = &mut self.splits[side];
                let (low, rest) = first.run(frame[side], lower);
                let (mid, high) = second.run(rest, upper);
                let (a, b) = delay.run(low, upper);
                bands[0][side] = a + b;
                bands[1][side] = mid;
                bands[2][side] = high;
            }
            *frame.first_chunk_mut().expect("a frame has two sides") = [0.0f32; 2];
            for (band, sides) in bands.iter().enumerate() {
                let peak = sides[0].abs().max(sides[1].abs());
                let level = &mut self.level[band];
                let speed = if peak > *level {
                    attack[band]
                } else {
                    release[band]
                };
                *level += (peak - *level) * speed;
                let db = ott.depth * change(band, *level) + trim[band];
                let gain = 10f32.powf(db / 20.0);
                frame[0] += sides[0] * gain;
                frame[1] += sides[1] * gain;
            }
        }
    }
}

/// How many dB a band is turned up or down when it is at `level`.
fn change(band: usize, level: f32) -> f32 {
    let db = 20.0 * level.max(1e-7).log10();
    if db > LOUD[band] {
        (LOUD[band] - db) * (1.0 - OVER) + MAKEUP[band]
    } else if db < QUIET[band] {
        let lift = ((QUIET[band] - db) * UNDER).min(MAX_LIFT);
        (lift + MAKEUP[band]) * ((db - HUSH) / HUSH_RANGE).clamp(0.0, 1.0)
    } else {
        MAKEUP[band]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    /// A tone at `hz` through the effect; its settled level, next to going in.
    fn gain_db(ott: &OttFx, hz: f32, db: f32) -> f32 {
        let level = 10f32.powf(db / 20.0);
        let mut buf: Vec<f32> = (0..96_000)
            .flat_map(|i| {
                let v = (std::f32::consts::TAU * hz * i as f32 / RATE).sin() * level;
                [v, v]
            })
            .collect();
        OttState::new().process(ott, RATE, &mut buf);
        let peak = buf[96_000..].iter().fold(0.0f32, |m, s| m.max(s.abs()));
        20.0 * (peak / level).log10()
    }

    #[test]
    fn at_no_depth_it_changes_no_level() {
        let ott = OttFx {
            depth: 0.0,
            ..OttFx::default()
        };
        for hz in [40.0, 120.0, 700.0, 2_500.0, 9_000.0] {
            let gain = gain_db(&ott, hz, -12.0);
            assert!(gain.abs() < 0.3, "{hz} Hz changed by {gain} dB");
        }
    }

    #[test]
    fn loud_goes_down_quiet_comes_up_and_hiss_is_left() {
        let ott = OttFx {
            depth: 1.0,
            ..OttFx::default()
        };
        for hz in [50.0, 700.0, 8_000.0] {
            let (loud, quiet) = (gain_db(&ott, hz, -3.0), gain_db(&ott, hz, -55.0));
            assert!(loud < -8.0, "{hz} Hz: loud by {loud} dB");
            assert!(quiet > 15.0, "{hz} Hz: quiet by {quiet} dB");
            let hiss = gain_db(&ott, hz, -90.0);
            assert!(hiss.abs() < 1.0, "{hz} Hz: hiss by {hiss} dB");
        }
    }

    #[test]
    fn a_band_trim_moves_only_its_band() {
        let ott = OttFx {
            depth: 0.0,
            high_db: 12.0,
            ..OttFx::default()
        };
        assert!(gain_db(&ott, 60.0, -20.0).abs() < 0.3);
        assert!((gain_db(&ott, 10_000.0, -20.0) - 12.0).abs() < 0.5);
    }
}
