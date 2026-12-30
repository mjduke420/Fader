//! The microphone's audio on its way into the engine. The input and output
//! devices each run on their own clock, so a plain queue between them would
//! slowly fill up or run dry. The feed reads the queue a hair faster or
//! slower to keep a small, steady reserve in it.

use rtrb::Consumer;

/// The reserve kept in the queue to begin with, in seconds: as short as
/// works, since it is heard as delay.
const RESERVE: f32 = 0.003;
/// A queue that runs dry gets a bigger reserve, up to this.
const MAX_RESERVE: f32 = 0.040;
/// How often the reserve is checked, in seconds of audio.
const CHECK_EVERY: f32 = 0.5;
/// The reserve is brought back over about this long, in seconds...
const CATCH_UP: f32 = 2.0;
/// ...by at most this change of speed (5 cents, too little to hear).
const MAX_DRIFT: f32 = 0.003;
/// This much too much in the queue, in seconds, is dropped at once.
const TOO_MUCH: f32 = 0.030;
/// Seconds to fade in after starting or running dry, so it does not click.
const FADE_IN: f32 = 0.005;

/// The engine's end of the microphone.
pub struct MicFeed {
    incoming: Consumer<f32>,
    channels: usize,
    rate: f32,
    /// The last four samples read, and how far between the middle two we are.
    /// One row for each side; a mono feed uses only the first.
    recent: [[f32; 4]; 2],
    stereo: bool,
    between: f32,
    /// False until enough is waiting to start, and after running dry.
    running: bool,
    fade: f32,
    reserve: f32,
    drift: f32,
    /// The least that was waiting since the last check, and when that is due.
    lowest: usize,
    until_check: f32,
    /// How much is waiting on average, in input frames.
    waiting: f32,
}

impl MicFeed {
    /// `incoming` carries interleaved audio with `channels` channels at
    /// `rate`; the first two are mixed to one voice.
    pub fn new(incoming: Consumer<f32>, channels: usize, rate: u32) -> Self {
        let rate = rate.max(8_000) as f32;
        Self {
            incoming,
            channels: channels.max(1),
            rate,
            recent: [[0.0; 4]; 2],
            stereo: false,
            between: 0.0,
            running: false,
            fade: 0.0,
            reserve: RESERVE * rate,
            drift: 0.0,
            lowest: usize::MAX,
            until_check: CHECK_EVERY * rate,
            waiting: 0.0,
        }
    }

    /// Keeps the first two channels apart, for a guitar amp: it is recorded
    /// as it is, without the voice's effects.
    pub fn in_stereo(mut self) -> Self {
        self.stereo = true;
        self
    }

    pub fn is_stereo(&self) -> bool {
        self.stereo
    }

    /// Seconds a sample waits in the queue on average.
    pub fn delay(&self) -> f32 {
        self.waiting / self.rate
    }

    /// Fills `out` with the next mono frames at `out_rate`, or silence
    /// while the microphone has nothing to give.
    pub fn read(&mut self, out: &mut [f32], out_rate: f32) {
        self.read_sides(out, None, out_rate);
    }

    /// The same for both sides of a stereo feed, which are equally long.
    pub fn read_stereo(&mut self, left: &mut [f32], right: &mut [f32], out_rate: f32) {
        self.read_sides(left, Some(right), out_rate);
    }

    fn read_sides(&mut self, out: &mut [f32], mut right: Option<&mut [f32]>, out_rate: f32) {
        let waiting = self.frames_waiting();
        if !self.running {
            // Twice the reserve, as what waits falls between deliveries.
            if (waiting as f32) < self.reserve * 2.0 + 4.0 {
                out.fill(0.0);
                if let Some(right) = right {
                    right.fill(0.0);
                }
                return;
            }
            self.running = true;
            self.fade = 0.0;
            self.recent = [[0.0; 4]; 2];
            self.waiting = waiting as f32;
            self.lowest = usize::MAX;
            self.until_check = CHECK_EVERY * self.rate;
        }
        let step = self.rate / out_rate * (1.0 + self.drift);
        let fade = 1.0 / (FADE_IN * out_rate);
        for index in 0..out.len() {
            while self.between >= 1.0 {
                let Some(next) = self.next_frame() else {
                    self.ran_dry();
                    out[index..].fill(0.0);
                    if let Some(right) = right {
                        right[index..].fill(0.0);
                    }
                    return;
                };
                for (recent, next) in self.recent.iter_mut().zip(next) {
                    recent.rotate_left(1);
                    recent[3] = next;
                }
                self.between -= 1.0;
            }
            self.fade = (self.fade + fade).min(1.0);
            out[index] = hermite(&self.recent[0], self.between) * self.fade;
            if let Some(right) = &mut right {
                right[index] = hermite(&self.recent[1], self.between) * self.fade;
            }
            self.between += step;
        }
        self.keep_reserve(out.len() as f32 * step);
    }

    fn frames_waiting(&self) -> usize {
        self.incoming.slots() / self.channels
    }

    /// The next frame's two sides, which are the same unless in stereo.
    fn next_frame(&mut self) -> Option<[f32; 2]> {
        if self.frames_waiting() == 0 {
            return None;
        }
        let (mut sum, mut used) = (0.0, 0.0);
        let mut sides = [0.0; 2];
        for channel in 0..self.channels {
            let sample = self.incoming.pop().ok()?;
            if let Some(side) = sides.get_mut(channel).filter(|_| sample.is_finite()) {
                sum += sample;
                used += 1.0;
                *side = sample;
            }
        }
        if self.stereo && self.channels > 1 {
            return Some(sides);
        }
        Some([sum / f32::max(used, 1.0); 2])
    }

    fn ran_dry(&mut self) {
        self.running = false;
        self.drift = 0.0;
        self.between = 0.0;
        self.reserve = (self.reserve * 1.5).min(MAX_RESERVE * self.rate);
    }

    /// Now and then compares the least that was waiting with the reserve,
    /// and sets the reading speed to bring the two together.
    fn keep_reserve(&mut self, read: f32) {
        let waiting = self.frames_waiting();
        self.waiting += (waiting as f32 - self.waiting) * (read / (CHECK_EVERY * self.rate));
        self.lowest = self.lowest.min(waiting);
        self.until_check -= read;
        if self.until_check > 0.0 {
            return;
        }
        let mut extra = self.lowest as f32 - self.reserve;
        if extra > TOO_MUCH * self.rate {
            let samples = (extra as usize * self.channels).min(self.incoming.slots());
            if let Ok(chunk) = self.incoming.read_chunk(samples) {
                chunk.commit_all();
            }
            self.waiting -= extra;
            self.fade = 0.0;
            extra = 0.0;
        }
        self.drift = (extra / (CATCH_UP * self.rate)).clamp(-MAX_DRIFT, MAX_DRIFT);
        self.lowest = usize::MAX;
        self.until_check = CHECK_EVERY * self.rate;
    }
}

/// A smooth curve through four samples, read `t` of the way from the second
/// to the third.
#[inline]
pub fn hermite(s: &[f32; 4], t: f32) -> f32 {
    let c1 = 0.5 * (s[2] - s[0]);
    let c2 = s[0] - 2.5 * s[1] + 2.0 * s[2] - 0.5 * s[3];
    let c3 = 0.5 * (s[3] - s[0]) + 1.5 * (s[1] - s[2]);
    ((c3 * t + c2) * t + c1) * t + s[1]
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtrb::RingBuffer;

    const RATE: f32 = 48_000.0;

    /// Runs a microphone whose clock is off by `skew` for `seconds`, giving
    /// audio in lumps of `lump` frames. Returns what the engine heard, and
    /// the least and most seconds of delay in the second half.
    fn run(mic_rate: u32, skew: f64, lump: usize, seconds: f64) -> (Vec<f32>, f32, f32) {
        let (mut tx, rx) = RingBuffer::new(96_000);
        let mut feed = MicFeed::new(rx, 1, mic_rate);
        let (mut owed, mut sent) = (0.0f64, 0usize);
        let mut heard = Vec::new();
        let (mut least, mut most) = (f32::MAX, 0.0f32);
        let blocks = (seconds * f64::from(RATE) / 64.0) as usize;
        for block in 0..blocks {
            owed += 64.0 * f64::from(mic_rate) * (1.0 + skew) / f64::from(RATE);
            while owed >= lump as f64 {
                for _ in 0..lump {
                    let t = sent as f32 / mic_rate as f32;
                    let _ = tx.push((std::f32::consts::TAU * (200.0 * t).fract()).sin() * 0.5);
                    sent += 1;
                }
                owed -= lump as f64;
            }
            let mut out = [0.0; 64];
            feed.read(&mut out, RATE);
            heard.extend_from_slice(&out);
            if block > blocks / 2 {
                least = least.min(feed.delay());
                most = most.max(feed.delay());
            }
        }
        (heard, least, most)
    }

    /// The largest step between neighbouring samples: a gap or click stands
    /// far above a 200 Hz tone's own.
    fn worst_step(audio: &[f32]) -> f32 {
        audio
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0, f32::max)
    }

    #[test]
    fn a_microphone_on_another_clock_never_gaps_or_piles_up() {
        for (rate, skew) in [(48_000, 2e-4), (48_000, -2e-4), (44_100, 1e-4)] {
            let (heard, _, most) = run(rate, skew, 128, 30.0);
            let settled = &heard[heard.len() / 3..];
            let step = worst_step(settled);
            assert!(step < 0.016, "{rate} {skew}: a jump of {step}");
            assert!(most < 0.015, "{rate} {skew}: {most} s of delay");
        }
    }

    #[test]
    fn a_microphone_that_delivers_in_big_lumps_settles_without_gaps() {
        let (heard, _, most) = run(48_000, 0.0, 1_024, 20.0);
        let step = worst_step(&heard[heard.len() / 2..]);
        assert!(step < 0.016, "a jump of {step}");
        assert!(most < 0.060, "{most} s of delay");
    }

    #[test]
    fn a_backlog_is_dropped_and_not_heard_as_delay() {
        let (mut tx, rx) = RingBuffer::new(96_000);
        for _ in 0..48_000 {
            tx.push(0.1).unwrap();
        }
        let mut feed = MicFeed::new(rx, 1, 48_000);
        let mut out = [0.0; 64];
        for _ in 0..1_000 {
            for _ in 0..64 {
                let _ = tx.push(0.1);
            }
            feed.read(&mut out, RATE);
        }
        assert!(feed.delay() < 0.02, "{} s of delay", feed.delay());
    }

    #[test]
    fn an_unplugged_microphone_is_silence() {
        let (tx, rx) = RingBuffer::new(1_024);
        drop(tx);
        let mut feed = MicFeed::new(rx, 2, 48_000);
        let mut out = [1.0; 64];
        feed.read(&mut out, RATE);
        assert_eq!(out, [0.0; 64]);
    }

    #[test]
    fn stereo_inputs_are_mixed_to_one_voice() {
        let (mut tx, rx) = RingBuffer::new(9_600);
        for _ in 0..4_800 {
            tx.push(0.4).unwrap();
            tx.push(0.2).unwrap();
        }
        let mut feed = MicFeed::new(rx, 2, 48_000);
        let mut out = [0.0; 1_024];
        feed.read(&mut out, RATE);
        assert!((out[1_000] - 0.3).abs() < 1e-4, "{}", out[1_000]);
    }

    #[test]
    fn a_stereo_feed_keeps_its_sides_and_mono_goes_to_both() {
        for (channels, expected) in [(2, [0.4, 0.2]), (1, [0.4, 0.4])] {
            let (mut tx, rx) = RingBuffer::new(9_600);
            for _ in 0..4_800 {
                for side in &[0.4, 0.2][..channels] {
                    tx.push(*side).unwrap();
                }
            }
            let mut feed = MicFeed::new(rx, channels, 44_100).in_stereo();
            let (mut left, mut right) = ([0.0; 1_024], [0.0; 1_024]);
            feed.read_stereo(&mut left, &mut right, RATE);
            assert!((left[1_000] - expected[0]).abs() < 1e-4);
            assert!((right[1_000] - expected[1]).abs() < 1e-4);
        }
    }
}
