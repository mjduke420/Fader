//! Recording the finished voice in time with the music. A take waits for
//! the next line (the pattern's top, a bar, or live mode's launch line) and
//! then runs for a whole number of bars. The singer hears the music late
//! and is heard late, so recording starts that much after the line, and the
//! take lines up with the beat when it is played back.

use fader_core::{MAX_PATTERN_BARS, MIN_BPM};
use std::sync::atomic::{AtomicU32, Ordering};

const BEATS_PER_BAR: f32 = 4.0;
/// Seconds faded at each end, so the loop does not click.
const EDGE: f32 = 0.004;

/// A vocal being recorded. Made by the UI thread with room for the longest
/// take, filled by the engine, and handed back when done or cancelled.
pub struct VoiceTake {
    /// The voice, one channel, or a guitar's left side.
    pub audio: Vec<f32>,
    /// A guitar's right side; a voice has none.
    pub right: Option<Vec<f32>>,
    pub bars: u32,
    /// Where on the playhead it began, in ticks.
    pub start: u32,
    /// False if it was stopped before its end.
    pub finished: bool,
    /// Seconds from the engine to the singer's ears and from the microphone
    /// back to the engine, outside the engine's own delay.
    delay: f32,
}

impl VoiceTake {
    pub fn new(bars: u32, delay: f32, rate: f32) -> Self {
        let bars = bars.clamp(1, MAX_PATTERN_BARS);
        // At the slowest tempo, in case it is turned down before the start.
        let longest = bars as f32 * BEATS_PER_BAR * 60.0 / MIN_BPM * rate;
        Self {
            audio: Vec::with_capacity(longest as usize + 1),
            right: None,
            bars,
            start: 0,
            finished: false,
            delay,
        }
    }

    /// A take of the guitar, in stereo.
    pub fn guitar(bars: u32, delay: f32, rate: f32) -> Self {
        let mut take = Self::new(bars, delay, rate);
        take.right = Some(Vec::with_capacity(take.audio.capacity()));
        take
    }

    pub fn is_guitar(&self) -> bool {
        self.right.is_some()
    }

    /// Exact silence from start to end.
    pub fn is_silent(&self) -> bool {
        let mut all = self.audio.iter().chain(self.right.iter().flatten());
        all.all(|s| *s == 0.0)
    }

    /// The take as interleaved stereo with its ends faded, ready to save.
    pub fn stereo(&self, rate: f32) -> Vec<f32> {
        let edge = (EDGE * rate).max(1.0);
        let count = self.audio.len();
        let right = self.right.as_ref().unwrap_or(&self.audio);
        self.audio
            .iter()
            .zip(right)
            .enumerate()
            .flat_map(|(i, (&l, &r))| {
                let from_end = i.min(count - 1 - i) as f32;
                let fade = (from_end / edge).min(1.0);
                [l * fade, r * fade]
            })
            .collect()
    }
}

/// How a take is going, for the screen.
pub struct TakeState {
    /// 0 nothing, 1 waiting, 2 recording.
    phase: AtomicU32,
    /// Beats until it starts, or the share recorded, as float bits.
    amount: AtomicU32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TakeProgress {
    Idle,
    /// Beats until recording starts.
    Waiting(f32),
    /// How much is recorded, 0 to 1.
    Recording(f32),
}

impl TakeState {
    pub(super) fn new() -> Self {
        Self {
            phase: AtomicU32::new(0),
            amount: AtomicU32::new(0),
        }
    }

    pub fn progress(&self) -> TakeProgress {
        let amount = f32::from_bits(self.amount.load(Ordering::Relaxed));
        match self.phase.load(Ordering::Relaxed) {
            1 => TakeProgress::Waiting(amount),
            2 => TakeProgress::Recording(amount),
            _ => TakeProgress::Idle,
        }
    }

    pub(crate) fn publish(&self, progress: TakeProgress) {
        let (phase, amount) = match progress {
            TakeProgress::Idle => (0, 0.0),
            TakeProgress::Waiting(beats) => (1, beats),
            TakeProgress::Recording(share) => (2, share),
        };
        self.amount.store(amount.to_bits(), Ordering::Relaxed);
        self.phase.store(phase, Ordering::Relaxed);
    }
}

/// The next line in a block: how many frames into it, and its tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub frame: usize,
    pub tick: u32,
}

/// The engine's side of a take.
pub struct TakeRecorder {
    take: Option<Box<VoiceTake>>,
    /// Lines to let go by first: one when the music starts with the take,
    /// so there is a lead-in.
    skip: u32,
    /// Once started: frames until the voice for the line arrives, and how
    /// many frames to record.
    started: Option<(usize, usize)>,
}

impl TakeRecorder {
    pub const fn new() -> Self {
        Self {
            take: None,
            skip: 0,
            started: None,
        }
    }

    /// Waits to record. Returns a take this one replaces, to be freed.
    pub fn arm(&mut self, take: Box<VoiceTake>, skip: u32) -> Option<Box<VoiceTake>> {
        self.skip = skip;
        self.started = None;
        self.take.replace(take)
    }

    pub fn cancel(&mut self) -> Option<Box<VoiceTake>> {
        self.started = None;
        self.take.take()
    }

    pub fn active(&self) -> bool {
        self.take.is_some()
    }

    pub fn progress(&self, beats_to_line: f32, beats_per_line: f32) -> TakeProgress {
        match (&self.take, self.started) {
            (None, _) => TakeProgress::Idle,
            (Some(_), None) => {
                TakeProgress::Waiting(beats_to_line + self.skip as f32 * beats_per_line)
            }
            (Some(take), Some((_, frames))) => {
                TakeProgress::Recording(take.audio.len() as f32 / frames.max(1) as f32)
            }
        }
    }

    /// Records a block of the voice, or of a guitar's two sides (`right` is
    /// the voice again for a voice); `line` is the line inside it, if any,
    /// and `engine_delay` how late the voice leaves the engine, in seconds.
    /// Returns the take once it is full.
    pub fn record(
        &mut self,
        voice: &[f32],
        right: &[f32],
        line: Option<Line>,
        engine_delay: f32,
        bpm: f32,
        rate: f32,
    ) -> Option<Box<VoiceTake>> {
        let take = self.take.as_mut()?;
        let mut from = 0;
        if self.started.is_none() {
            let line = line?;
            if self.skip > 0 {
                self.skip -= 1;
                return None;
            }
            let frames = take.bars as f32 * BEATS_PER_BAR * 60.0 / bpm * rate;
            let delay = ((take.delay + engine_delay).max(0.0) * rate).round() as usize;
            take.start = line.tick;
            from = line.frame;
            // Never more than there is room for: this must not allocate.
            let room = take.right.as_ref().map_or(usize::MAX, Vec::capacity);
            let frames = (frames.round() as usize)
                .min(take.audio.capacity())
                .min(room);
            self.started = Some((delay, frames));
        }
        let (wait, frames) = self.started.as_mut()?;
        let from = from.min(voice.len());
        let skipped = (voice.len() - from).min(*wait);
        *wait -= skipped;
        let from = from + skipped;
        let to = voice.len().min(from + *frames - take.audio.len());
        take.audio.extend_from_slice(&voice[from..to]);
        if let Some(side) = &mut take.right {
            side.extend_from_slice(&right[from..to]);
        }
        if take.audio.len() < *frames {
            return None;
        }
        take.finished = true;
        self.cancel()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_longest_take_at_the_slowest_tempo_fits_without_growing() {
        let take = VoiceTake::new(8, 0.0, 48_000.0);
        assert!(take.audio.capacity() >= 48 * 48_000);
        assert_eq!(VoiceTake::new(99, 0.0, 48_000.0).bars, 8);
    }

    #[test]
    fn a_saved_take_is_stereo_with_soft_ends() {
        let mut take = VoiceTake::new(1, 0.0, 48_000.0);
        assert!(take.stereo(48_000.0).is_empty());
        take.audio.extend([0.5; 4_800]);
        let stereo = take.stereo(48_000.0);
        assert_eq!(stereo.len(), 9_600);
        assert_eq!((stereo[0], stereo[9_599]), (0.0, 0.0));
        assert_eq!((stereo[4_800], stereo[4_801]), (0.5, 0.5));
    }

    #[test]
    fn a_new_take_hands_back_the_one_it_replaces() {
        let mut recorder = TakeRecorder::new();
        let take = || Box::new(VoiceTake::new(1, 0.0, 8_000.0));
        assert!(recorder.arm(take(), 0).is_none());
        assert!(recorder.arm(take(), 0).is_some());
        assert!(recorder.cancel().is_some_and(|t| !t.finished));
        assert!(!recorder.active());
    }
}
