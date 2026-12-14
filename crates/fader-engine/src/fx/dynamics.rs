//! The level effects: a ducker that dips a track after each trigger (the
//! pumping "side chain" sound) and a look-ahead brickwall limiter.
//! Buffers are allocated up front so processing never allocates.

use fader_core::{DuckFx, LimiterFx};

/// Seconds the ducker's gain takes to follow its curve, so a dip never clicks.
const DUCK_SMOOTHING: f32 = 0.001;
/// Seconds the limiter looks ahead, so it is already down when a peak arrives.
const LOOKAHEAD: f32 = 0.0015;

pub struct DuckState {
    /// Frames since the last trigger; far in the past to begin with.
    since: f32,
    gain: f32,
}

impl DuckState {
    pub fn new() -> Self {
        Self {
            since: f32::MAX,
            gain: 1.0,
        }
    }

    /// Dips `buf` (interleaved stereo) along the duck's curve, starting
    /// again from the bottom `hit` frames in, if it was triggered.
    pub fn process(&mut self, duck: &DuckFx, hit: Option<u32>, rate: f32, buf: &mut [f32]) {
        let smoothing = 1.0 - (-1.0 / (DUCK_SMOOTHING * rate)).exp();
        for (frame_index, frame) in buf.chunks_exact_mut(2).enumerate() {
            if hit == Some(frame_index as u32) {
                self.since = 0.0;
            }
            let target = duck.gain_after(self.since / rate);
            self.gain += (target - self.gain) * smoothing;
            self.since = (self.since + 1.0).min(f32::MAX);
            frame[0] *= self.gain;
            frame[1] *= self.gain;
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }
}

pub struct LimiterState {
    /// The input, delayed by the look-ahead, interleaved stereo.
    delay: Vec<f32>,
    pos: usize,
    /// The lowest gain needed by anything still in the look-ahead window,
    /// and how many frames until that sample has gone through.
    held: f32,
    hold: usize,
    gain: f32,
}

impl LimiterState {
    pub fn new(rate: f32) -> Self {
        let frames = ((LOOKAHEAD * rate) as usize).max(1);
        Self {
            delay: vec![0.0; frames * 2],
            pos: 0,
            held: 1.0,
            hold: 0,
            gain: 1.0,
        }
    }

    fn lookahead(&self) -> usize {
        self.delay.len() / 2
    }

    /// Boosts by the limiter's gain and keeps every peak under its ceiling.
    /// The sound comes out a look-ahead late.
    pub fn process(&mut self, limiter: &LimiterFx, rate: f32, buf: &mut [f32]) {
        let boost = db_to_gain(limiter.gain_db);
        let ceiling = db_to_gain(limiter.ceiling_db);
        let window = self.lookahead();
        // Fast enough to be all the way down before a peak leaves the delay.
        let attack = 1.0 - (-5.0 / window as f32).exp();
        let release = 1.0 - (-1.0 / (limiter.release.max(0.001) * rate)).exp();
        for frame in buf.chunks_exact_mut(2) {
            let input = [frame[0] * boost, frame[1] * boost];
            let peak = input[0].abs().max(input[1].abs());
            let needed = if peak > ceiling { ceiling / peak } else { 1.0 };
            if needed <= self.held {
                self.held = needed;
                self.hold = window;
            } else if self.hold > 0 {
                self.hold -= 1;
            } else {
                self.held = needed;
            }
            let speed = if self.held < self.gain {
                attack
            } else {
                release
            };
            self.gain += (self.held - self.gain) * speed;
            let at = self.pos * 2;
            let delayed = [self.delay[at], self.delay[at + 1]];
            self.delay[at] = input[0];
            self.delay[at + 1] = input[1];
            self.pos = (self.pos + 1) % window;
            for side in 0..2 {
                // The smoothing leaves a sliver over; the clamp takes it off.
                frame[side] = (delayed[side] * self.gain).clamp(-ceiling, ceiling);
            }
        }
    }

    pub fn reset(&mut self) {
        self.delay.fill(0.0);
        self.held = 1.0;
        self.hold = 0;
        self.gain = 1.0;
    }
}

fn db_to_gain(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    fn steady(frames: usize, level: f32) -> Vec<f32> {
        vec![level; frames * 2]
    }

    fn level_at(buf: &[f32], seconds: f32) -> f32 {
        buf[(seconds * RATE) as usize * 2]
    }

    #[test]
    fn a_trigger_dips_the_track_and_it_comes_back_up() {
        let duck = DuckFx {
            on: true,
            depth: 0.9,
            release: 0.2,
            ..DuckFx::default()
        };
        let mut state = DuckState::new();
        let mut buf = steady(RATE as usize / 2, 1.0);
        state.process(&duck, Some(100), RATE, &mut buf);
        assert!(buf[0] > 0.99, "untouched before the trigger");
        let low = level_at(&buf, 0.01);
        assert!(low < 0.2, "down after the trigger: {low}");
        assert!(level_at(&buf, 0.1) > low);
        assert!(level_at(&buf, 0.3) > 0.99, "back up after the release");
    }

    #[test]
    fn a_duck_never_triggered_leaves_the_track_alone() {
        let mut state = DuckState::new();
        let mut buf = steady(1000, 0.5);
        state.process(&DuckFx::default(), None, RATE, &mut buf);
        assert!(buf.iter().all(|&s| (s - 0.5).abs() < 1e-6));
    }

    #[test]
    fn the_limiter_keeps_loud_audio_under_its_ceiling() {
        let limiter = LimiterFx {
            on: true,
            gain_db: 12.0,
            ceiling_db: -1.0,
            ..LimiterFx::default()
        };
        let ceiling = db_to_gain(-1.0);
        let mut state = LimiterState::new(RATE);
        let mut buf: Vec<f32> = (0..RATE as usize)
            .flat_map(|i| {
                let s = (i as f32 * 0.05).sin() * if i % 9000 < 50 { 1.0 } else { 0.4 };
                [s, -s]
            })
            .collect();
        state.process(&limiter, RATE, &mut buf);
        let peak = buf.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(peak <= ceiling + 1e-6, "{peak}");
        assert!(peak > ceiling * 0.9, "and it is loud: {peak}");
    }

    #[test]
    fn quiet_audio_comes_through_the_limiter_unchanged_only_later() {
        let mut state = LimiterState::new(RATE);
        let window = state.lookahead();
        let mut buf = steady(window * 3, 0.1);
        state.process(&LimiterFx::default(), RATE, &mut buf);
        assert_eq!(buf[0], 0.0, "the look-ahead delays it");
        assert!((buf[window * 2 + 2] - 0.1).abs() < 1e-6);
    }
}
