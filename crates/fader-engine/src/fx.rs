//! Per-mixer-track effects: low-pass filter, tempo-synced delay and reverb.
//! All buffers are allocated up front so processing never allocates.

use fader_core::TrackFx;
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

pub struct FxState {
    filter_ic1: [f32; 2],
    filter_ic2: [f32; 2],
    delay: Vec<f32>,
    delay_pos: usize,
    reverb: Reverb,
}

impl FxState {
    pub fn new(rate: f32) -> Self {
        let delay_frames = rate as usize * MAX_DELAY_SECONDS;
        Self {
            filter_ic1: [0.0; 2],
            filter_ic2: [0.0; 2],
            delay: vec![0.0; delay_frames.max(2) * 2],
            delay_pos: 0,
            reverb: Reverb::new(rate),
        }
    }

    /// Runs the enabled effects over an interleaved stereo buffer, in place.
    pub fn process(&mut self, fx: &TrackFx, bpm: f32, rate: f32, buf: &mut [f32]) {
        if fx.filter.on {
            self.filter(fx.filter.cutoff, fx.filter.resonance, rate, buf);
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

    fn filter(&mut self, cutoff: f32, resonance: f32, rate: f32, buf: &mut [f32]) {
        let g = (PI * cutoff.clamp(20.0, rate * 0.45) / rate).tan();
        let k = 2.0 - 1.9 * resonance.clamp(0.0, 1.0);
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        for frame in buf.chunks_exact_mut(2) {
            for side in 0..2 {
                let v3 = frame[side] - self.filter_ic2[side];
                let v1 = a1 * self.filter_ic1[side] + a2 * v3;
                let v2 = self.filter_ic2[side] + a2 * self.filter_ic1[side] + a3 * v3;
                self.filter_ic1[side] = 2.0 * v1 - self.filter_ic1[side];
                self.filter_ic2[side] = 2.0 * v2 - self.filter_ic2[side] + ANTI_DENORMAL;
                frame[side] = v2;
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
}
