//! Per-mixer-track effects: guitar amp, parametric EQ, bitcrusher, filter,
//! tempo-synced delay and reverb.
//! All buffers are allocated up front so processing never allocates.

mod amp;
mod dynamics;
mod ott;
mod saturate;

use crate::svf::Svf;
use amp::AmpState;
use dynamics::{DuckState, LimiterState};
use fader_core::{CrushFx, DuckFx, EqBand, EqFx, EqShape, FilterFx, LimiterFx, TrackFx, EQ_BANDS};
use ott::OttState;
use saturate::SaturatorState;
use std::f32::consts::PI;

const MAX_DELAY_SECONDS: usize = 2;
const COMB_TUNING: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const ALLPASS_TUNING: [usize; 4] = [556, 441, 341, 225];
const STEREO_SPREAD: usize = 23;
const REVERB_INPUT_GAIN: f32 = 0.015;
const REVERB_WET_GAIN: f32 = 3.0;
/// Keeps feedback paths out of denormal range.
const ANTI_DENORMAL: f32 = 1e-20;

struct Comb {
    buf: Vec<f32>,
    pos: usize,
    store: f32,
}

impl Comb {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len.max(1)],
            pos: 0,
            store: 0.0,
        }
    }

    #[inline]
    fn process(&mut self, input: f32, feedback: f32, damp: f32) -> f32 {
        let out = self.buf[self.pos];
        self.store = out * (1.0 - damp) + self.store * damp + ANTI_DENORMAL;
        self.buf[self.pos] = input + self.store * feedback;
        self.pos = (self.pos + 1) % self.buf.len();
        out
    }
}

struct Allpass {
    buf: Vec<f32>,
    pos: usize,
}

impl Allpass {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len.max(1)],
            pos: 0,
        }
    }

    #[inline]
    fn process(&mut self, input: f32) -> f32 {
        let delayed = self.buf[self.pos];
        self.buf[self.pos] = input + delayed * 0.5;
        self.pos = (self.pos + 1) % self.buf.len();
        delayed - input
    }
}

/// A Freeverb-style reverb: parallel damped combs into series allpasses.
struct Reverb {
    combs: [Vec<Comb>; 2],
    allpasses: [Vec<Allpass>; 2],
}

impl Reverb {
    fn new(rate: f32) -> Self {
        let scale = rate / 44_100.0;
        let build = |spread: usize| {
            let combs = COMB_TUNING
                .iter()
                .map(|&n| Comb::new(((n + spread) as f32 * scale) as usize))
                .collect();
            let allpasses = ALLPASS_TUNING
                .iter()
                .map(|&n| Allpass::new(((n + spread) as f32 * scale) as usize))
                .collect();
            (combs, allpasses)
        };
        let (left_combs, left_allpasses) = build(0);
        let (right_combs, right_allpasses) = build(STEREO_SPREAD);
        Self {
            combs: [left_combs, right_combs],
            allpasses: [left_allpasses, right_allpasses],
        }
    }

    fn process(&mut self, size: f32, damp: f32, mix: f32, buf: &mut [f32]) {
        let feedback = 0.7 + 0.28 * size.clamp(0.0, 1.0);
        let damp = damp.clamp(0.0, 1.0) * 0.4;
        for frame in buf.chunks_exact_mut(2) {
            let input = (frame[0] + frame[1]) * REVERB_INPUT_GAIN;
            for side in 0..2 {
                let mut wet: f32 = self.combs[side]
                    .iter_mut()
                    .map(|c| c.process(input, feedback, damp))
                    .sum();
                for allpass in &mut self.allpasses[side] {
                    wet = allpass.process(wet);
                }
                frame[side] += wet * REVERB_WET_GAIN * mix;
            }
        }
    }
}

/// A band this close to 0 dB is skipped.
const EQ_FLAT: f32 = 0.01;

/// Filter coefficients (b0, b1, b2, a1, a2) for one EQ band, from Robert
/// Bristow-Johnson's audio EQ cookbook.
fn band_coeffs(band: &EqBand, rate: f32) -> [f32; 5] {
    let a = 10f32.powf(band.gain / 40.0);
    let w = 2.0 * PI * band.freq.clamp(20.0, rate * 0.45) / rate;
    let (sin, cos) = w.sin_cos();
    let alpha = sin / (2.0 * band.q.max(0.1));
    let shelf = 2.0 * a.sqrt() * alpha;
    let (b0, b1, b2, a0, a1, a2) = match band.shape {
        EqShape::Peak => (
            1.0 + alpha * a,
            -2.0 * cos,
            1.0 - alpha * a,
            1.0 + alpha / a,
            -2.0 * cos,
            1.0 - alpha / a,
        ),
        EqShape::LowShelf => (
            a * ((a + 1.0) - (a - 1.0) * cos + shelf),
            2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
            a * ((a + 1.0) - (a - 1.0) * cos - shelf),
            (a + 1.0) + (a - 1.0) * cos + shelf,
            -2.0 * ((a - 1.0) + (a + 1.0) * cos),
            (a + 1.0) + (a - 1.0) * cos - shelf,
        ),
        EqShape::HighShelf => (
            a * ((a + 1.0) + (a - 1.0) * cos + shelf),
            -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
            a * ((a + 1.0) + (a - 1.0) * cos - shelf),
            (a + 1.0) - (a - 1.0) * cos + shelf,
            2.0 * ((a - 1.0) - (a + 1.0) * cos),
            (a + 1.0) - (a - 1.0) * cos - shelf,
        ),
    };
    [b0 / a0, b1 / a0, b2 / a0, a1 / a0, a2 / a0]
}

/// How much the whole EQ boosts or cuts a frequency, in dB; for drawing its curve.
pub fn eq_response_db(eq: &EqFx, rate: f32, freq: f32) -> f32 {
    let w = 2.0 * PI * freq / rate;
    let (s1, c1) = w.sin_cos();
    let (s2, c2) = (2.0 * w).sin_cos();
    eq.bands
        .iter()
        .filter(|band| band.gain.abs() >= EQ_FLAT)
        .map(|band| {
            let [b0, b1, b2, a1, a2] = band_coeffs(band, rate);
            let top = (b0 + b1 * c1 + b2 * c2).powi(2) + (b1 * s1 + b2 * s2).powi(2);
            let bottom = (1.0 + a1 * c1 + a2 * c2).powi(2) + (a1 * s1 + a2 * s2).powi(2);
            10.0 * (top / bottom.max(1e-20)).max(1e-20).log10()
        })
        .sum()
}

pub struct FxState {
    amp: AmpState,
    /// Filter memory of each EQ band, for the left and right side.
    eq: [[[f32; 2]; 2]; EQ_BANDS],
    /// Filter memory of the left and right side.
    filter: [[f32; 2]; 2],
    /// How far through the current held sample the crusher is, 0..1.
    crush_phase: f32,
    crush_hold: [f32; 2],
    saturate: SaturatorState,
    ott: OttState,
    delay: Vec<f32>,
    delay_pos: usize,
    reverb: Reverb,
    duck: DuckState,
    limiter: LimiterState,
}

impl FxState {
    pub fn new(rate: f32) -> Self {
        let delay_frames = rate as usize * MAX_DELAY_SECONDS;
        Self {
            amp: AmpState::default(),
            eq: [[[0.0; 2]; 2]; EQ_BANDS],
            filter: [[0.0; 2]; 2],
            crush_phase: 1.0,
            crush_hold: [0.0; 2],
            saturate: SaturatorState::default(),
            ott: OttState::new(),
            delay: vec![0.0; delay_frames.max(2) * 2],
            delay_pos: 0,
            reverb: Reverb::new(rate),
            duck: DuckState::new(),
            limiter: LimiterState::new(rate),
        }
    }

    /// Runs the enabled effects over an interleaved stereo buffer, in place.
    pub fn process(&mut self, fx: &TrackFx, bpm: f32, rate: f32, buf: &mut [f32]) {
        if fx.amp.on {
            self.amp.process(&fx.amp, rate, buf);
        } else {
            self.amp.reset();
        }
        if fx.eq.on {
            self.equalise(&fx.eq, rate, buf);
        } else {
            // Start clean next time, not from sound of long ago.
            self.eq = [[[0.0; 2]; 2]; EQ_BANDS];
        }
        if fx.crush.on {
            self.crush(&fx.crush, rate, buf);
        } else {
            self.crush_phase = 1.0;
            self.crush_hold = [0.0; 2];
        }
        if fx.saturate.on {
            self.saturate.process(&fx.saturate, buf);
        } else {
            self.saturate.reset();
        }
        if fx.filter.on {
            self.filter(&fx.filter, rate, buf);
        }
        if fx.ott.on {
            self.ott.process(&fx.ott, rate, buf);
        } else {
            self.ott.reset();
        }
        if fx.delay.on {
            let seconds = fx.delay.steps as f32 * 15.0 / bpm.max(1.0);
            self.delay(seconds * rate, fx.delay.feedback, fx.delay.mix, buf);
        }
        if fx.reverb.on {
            self.reverb
                .process(fx.reverb.size, fx.reverb.damp, fx.reverb.mix, buf);
        }
    }

    /// The limiter, kept out of [`FxState::process`] so the master can run it
    /// after its fader and nothing turns the mix up past the ceiling.
    pub fn limit(&mut self, limiter: &LimiterFx, rate: f32, buf: &mut [f32]) {
        if limiter.on {
            self.limiter.process(limiter, rate, buf);
        } else {
            self.limiter.reset();
        }
    }

    /// Dips the track after its trigger, `hit` frames into this block if it
    /// sounded. Runs after the rest of the chain, so echoes dip too.
    pub fn duck(&mut self, duck: &DuckFx, hit: Option<u32>, rate: f32, buf: &mut [f32]) {
        if duck.on {
            self.duck.process(duck, hit, rate, buf);
        } else {
            self.duck.reset();
        }
    }

    fn equalise(&mut self, eq: &EqFx, rate: f32, buf: &mut [f32]) {
        for (band, memory) in eq.bands.iter().zip(&mut self.eq) {
            if band.gain.abs() < EQ_FLAT {
                *memory = [[0.0; 2]; 2];
                continue;
            }
            let [b0, b1, b2, a1, a2] = band_coeffs(band, rate);
            for frame in buf.chunks_exact_mut(2) {
                for side in 0..2 {
                    let x = frame[side];
                    let z = &mut memory[side];
                    let y = b0 * x + z[0];
                    z[0] = b1 * x - a1 * y + z[1];
                    z[1] = b2 * x - a2 * y + ANTI_DENORMAL;
                    frame[side] = y;
                }
            }
        }
    }

    /// Holds each sample for `rate / crush.rate` frames and rounds it to
    /// `crush.bits` bits, then mixes that with the dry sound.
    fn crush(&mut self, crush: &CrushFx, rate: f32, buf: &mut [f32]) {
        let step = (crush.rate / rate).clamp(1e-4, 1.0);
        let levels = 2f32.powf(crush.bits.clamp(1.0, 24.0) - 1.0);
        let mix = crush.mix.clamp(0.0, 1.0);
        for frame in buf.chunks_exact_mut(2) {
            if self.crush_phase >= 1.0 {
                self.crush_phase -= 1.0;
                for side in 0..2 {
                    self.crush_hold[side] = (frame[side] * levels).round() / levels;
                }
            }
            self.crush_phase += step;
            for side in 0..2 {
                frame[side] += (self.crush_hold[side] - frame[side]) * mix;
            }
        }
    }

    fn filter(&mut self, fx: &FilterFx, rate: f32, buf: &mut [f32]) {
        let g = (PI * fx.cutoff.clamp(20.0, rate * 0.45) / rate).tan();
        let k = 2.0 - 1.9 * fx.resonance.clamp(0.0, 1.0);
        let svf = Svf::new(fx.kind, g, k);
        for frame in buf.chunks_exact_mut(2) {
            for (sample, memory) in frame.iter_mut().zip(&mut self.filter) {
                *sample = svf.run(*sample, memory);
                memory[1] += ANTI_DENORMAL;
            }
        }
    }

    fn delay(&mut self, frames: f32, feedback: f32, mix: f32, buf: &mut [f32]) {
        let capacity = self.delay.len() / 2;
        let frames = (frames as usize).clamp(1, capacity - 1);
        let feedback = feedback.clamp(0.0, 0.95);
        for frame in buf.chunks_exact_mut(2) {
            let read = (self.delay_pos + capacity - frames) % capacity;
            for side in 0..2 {
                let echo = self.delay[read * 2 + side];
                self.delay[self.delay_pos * 2 + side] =
                    frame[side] + echo * feedback + ANTI_DENORMAL;
                frame[side] += echo * mix;
            }
            self.delay_pos = (self.delay_pos + 1) % capacity;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    fn impulse(frames: usize) -> Vec<f32> {
        let mut buf = vec![0.0; frames * 2];
        buf[0] = 1.0;
        buf[1] = 1.0;
        buf
    }

    #[test]
    fn effects_that_are_off_leave_audio_untouched() {
        let mut state = FxState::new(RATE);
        let mut buf = impulse(64);
        let before = buf.clone();
        state.process(&TrackFx::default(), 120.0, RATE, &mut buf);
        assert_eq!(buf, before);
    }

    #[test]
    fn delay_echoes_after_the_synced_time() {
        let mut state = FxState::new(RATE);
        let mut fx = TrackFx::default();
        fx.delay.on = true;
        fx.delay.steps = 1;
        fx.delay.mix = 0.5;
        // One step at 120 bpm is 0.125 s, 6000 frames at 48 kHz.
        let mut buf = impulse(7000);
        state.process(&fx, 120.0, RATE, &mut buf);
        assert!((buf[6000 * 2] - 0.5).abs() < 1e-4);
        assert!(buf[3000 * 2].abs() < 1e-6);
    }

    #[test]
    fn low_pass_removes_a_high_tone_but_keeps_a_low_one() {
        let rms_after = |freq: f32| {
            let mut state = FxState::new(RATE);
            let mut fx = TrackFx::default();
            fx.filter.on = true;
            fx.filter.cutoff = 500.0;
            fx.filter.resonance = 0.0;
            let mut buf: Vec<f32> = (0..9600)
                .flat_map(|i| [(2.0 * PI * freq * i as f32 / RATE).sin(); 2])
                .collect();
            state.process(&fx, 120.0, RATE, &mut buf);
            (buf[4800..].iter().map(|s| s * s).sum::<f32>() / (buf.len() - 4800) as f32).sqrt()
        };
        assert!(rms_after(100.0) > 0.5);
        assert!(rms_after(8000.0) < 0.02);
    }

    fn crush(bits: f32, rate: f32, mix: f32) -> TrackFx {
        let mut fx = TrackFx::default();
        fx.crush.on = true;
        fx.crush.bits = bits;
        fx.crush.rate = rate;
        fx.crush.mix = mix;
        fx
    }

    fn ramp(frames: usize) -> Vec<f32> {
        (0..frames)
            .flat_map(|i| {
                let v = i as f32 / frames as f32 * 1.8 - 0.9;
                [v, -v]
            })
            .collect()
    }

    #[test]
    fn crushing_to_few_bits_leaves_only_a_few_levels() {
        let mut buf = ramp(4_800);
        FxState::new(RATE).process(&crush(2.0, RATE, 1.0), 120.0, RATE, &mut buf);
        let mut levels: Vec<i32> = buf.iter().map(|s| (s * 1000.0).round() as i32).collect();
        levels.sort_unstable();
        levels.dedup();
        // Two bits: -1, -0.5, 0, 0.5 (and 1 at the very top).
        assert!(levels.len() <= 5, "{} levels", levels.len());
    }

    #[test]
    fn a_lower_rate_holds_each_sample_for_several_frames() {
        let mut buf = ramp(4_800);
        // A quarter of the rate: each held value lasts four frames.
        FxState::new(RATE).process(&crush(16.0, RATE / 4.0, 1.0), 120.0, RATE, &mut buf);
        let left: Vec<f32> = buf.iter().step_by(2).copied().collect();
        for block in left.chunks_exact(4) {
            assert!(block.iter().all(|&v| v == block[0]), "block {block:?}");
        }
        assert_ne!(left[0], left[4]);
    }

    #[test]
    fn a_dry_crusher_changes_nothing() {
        let mut buf = ramp(256);
        let before = buf.clone();
        FxState::new(RATE).process(&crush(1.0, 400.0, 0.0), 120.0, RATE, &mut buf);
        assert_eq!(buf, before);
    }

    #[test]
    fn reverb_rings_on_after_the_input_stops_and_stays_bounded() {
        let mut state = FxState::new(RATE);
        let mut fx = TrackFx::default();
        fx.reverb.on = true;
        fx.reverb.size = 1.0;
        let mut buf = impulse(48_000);
        state.process(&fx, 120.0, RATE, &mut buf);
        let tail = buf[20_000..].iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(tail > 1e-4, "no tail");
        assert!(buf.iter().all(|s| s.is_finite() && s.abs() < 4.0));
    }

    fn eq_with(shape: EqShape, freq: f32, gain: f32) -> EqFx {
        let mut eq = EqFx {
            on: true,
            ..EqFx::default()
        };
        eq.bands[2] = EqBand {
            shape,
            freq,
            gain,
            q: 1.0,
        };
        eq
    }

    #[test]
    fn a_flat_eq_changes_nothing() {
        let eq = EqFx::default();
        assert_eq!(eq_response_db(&eq, RATE, 1_000.0), 0.0);
        let mut buf = impulse(64);
        FxState::new(RATE).equalise(&eq, RATE, &mut buf);
        assert_eq!(buf, impulse(64));
    }

    #[test]
    fn a_peak_boosts_its_frequency_and_leaves_far_ones_alone() {
        let eq = eq_with(EqShape::Peak, 1_000.0, 12.0);
        assert!((eq_response_db(&eq, RATE, 1_000.0) - 12.0).abs() < 0.1);
        assert!(eq_response_db(&eq, RATE, 50.0).abs() < 0.5);
        assert!(eq_response_db(&eq, RATE, 15_000.0).abs() < 0.5);
    }

    #[test]
    fn shelves_lift_their_side_only() {
        let low = eq_with(EqShape::LowShelf, 200.0, 9.0);
        assert!((eq_response_db(&low, RATE, 30.0) - 9.0).abs() < 0.5);
        assert!(eq_response_db(&low, RATE, 5_000.0).abs() < 0.3);
        let high = eq_with(EqShape::HighShelf, 4_000.0, -9.0);
        assert!((eq_response_db(&high, RATE, 18_000.0) + 9.0).abs() < 0.5);
        assert!(eq_response_db(&high, RATE, 100.0).abs() < 0.3);
    }

    #[test]
    fn the_processed_sound_matches_the_drawn_curve() {
        let eq = eq_with(EqShape::Peak, 1_000.0, 12.0);
        let mut buf: Vec<f32> = (0..9_600)
            .flat_map(|i| {
                let v = (2.0 * PI * 1_000.0 * i as f32 / RATE).sin() * 0.1;
                [v, v]
            })
            .collect();
        FxState::new(RATE).equalise(&eq, RATE, &mut buf);
        let peak = buf[9_600..].iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(
            (peak / 0.1 - 10f32.powf(12.0 / 20.0)).abs() < 0.1,
            "gain {}",
            peak / 0.1
        );
    }
}
