//! Singing along: the microphone through a gate, the pitch corrector and
//! the vocoder, and recording the result in time with the music.
//! All buffers are allocated up front so processing never allocates.

mod feed;
mod filter;
mod pitch;
mod take;
#[cfg(test)]
pub(crate) mod test_voice;
mod tuner;
mod vocoder;

pub use feed::MicFeed;
pub use take::{Line, TakeProgress, TakeRecorder, TakeState, VoiceTake};

use crate::engine::soft_clip;
use fader_core::singing::VOICE_GATE_OFF;
use fader_core::VoiceSettings;
use filter::Filter;
use std::sync::atomic::{AtomicU32, Ordering};
use tuner::Tuner;
use vocoder::Vocoder;

/// Rumble, footsteps and table knocks sit below this.
const RUMBLE: f32 = 75.0;
/// The gate opens at its setting and closes this much further down, so a
/// note dying away does not make it chatter.
const GATE_GRIP: f32 = 0.5;
const GATE_OPEN: f32 = 0.002;
const GATE_CLOSE: f32 = 0.060;
/// Seconds the gate stays open after the last loud moment.
const GATE_HOLD: f32 = 0.12;

/// What the voice is doing, for the screen.
pub struct VoiceState {
    peak: AtomicU32,
    /// The note sung in hundredths of a semitone and the note it is pulled
    /// to, both plus one so that 0 is no note.
    heard: AtomicU32,
    target: AtomicU32,
    pub take: TakeState,
}

impl VoiceState {
    pub(crate) fn new() -> Self {
        Self {
            peak: AtomicU32::new(0),
            heard: AtomicU32::new(0),
            target: AtomicU32::new(0),
            take: TakeState::new(),
        }
    }

    /// The loudest the microphone has been since the last call.
    pub fn take_peak(&self) -> f32 {
        f32::from_bits(self.peak.swap(0, Ordering::Relaxed))
    }

    /// The note being sung (a MIDI note with a fraction) and the note the
    /// corrector pulls it to.
    pub fn notes(&self) -> Option<(f32, u8)> {
        let heard = self.heard.load(Ordering::Relaxed).checked_sub(1)?;
        let target = self.target.load(Ordering::Relaxed).checked_sub(1)?;
        Some((heard as f32 / 100.0, target.min(127) as u8))
    }

    fn show(&self, peak: f32, notes: (Option<f32>, Option<i32>)) {
        self.peak.fetch_max(peak.to_bits(), Ordering::Relaxed);
        let heard = notes.0.map_or(0, |n| (n.max(0.0) * 100.0) as u32 + 1);
        let target = notes.1.map_or(0, |n| n.max(0) as u32 + 1);
        self.heard.store(heard, Ordering::Relaxed);
        self.target.store(target, Ordering::Relaxed);
    }

    fn hide(&self) {
        self.show(0.0, (None, None));
    }
}

/// The microphone's path through the engine.
pub struct Singer {
    feed: Option<Box<MicFeed>>,
    rumble: Filter,
    gate_level: f32,
    gate_hold: u32,
    tuner: Tuner,
    pub vocoder: Vocoder,
    rate: f32,
}

impl Singer {
    pub fn new(rate: f32) -> Self {
        Self {
            feed: None,
            rumble: Filter::high_pass(RUMBLE, 0.71, rate),
            gate_level: 0.0,
            gate_hold: 0,
            tuner: Tuner::new(rate),
            vocoder: Vocoder::new(rate),
            rate,
        }
    }

    /// Plugs in a microphone, or unplugs it with `None`. Returns the one
    /// that was there, to be freed off the audio thread.
    pub fn plug(&mut self, feed: Option<Box<MicFeed>>) -> Option<Box<MicFeed>> {
        std::mem::replace(&mut self.feed, feed)
    }

    pub fn plugged_in(&self) -> bool {
        self.feed.is_some()
    }

    /// True while a guitar is plugged in instead of a microphone.
    pub fn has_guitar(&self) -> bool {
        self.feed.as_ref().is_some_and(|f| f.is_stereo())
    }

    /// Seconds a guitar's sound waits in the queue.
    pub fn guitar_delay(&self) -> f32 {
        self.feed.as_ref().map_or(0.0, |f| f.delay())
    }

    /// Seconds from a sound reaching the queue to it leaving here.
    pub fn delay(&self, settings: &VoiceSettings) -> f32 {
        self.feed.as_ref().map_or(0.0, |f| f.delay()) + self.tuner.delay(&settings.tune)
    }

    /// Fills `out` with the next frames of the finished voice, before its
    /// level. False, leaving `out` alone, when no microphone is plugged in.
    pub fn sing(
        &mut self,
        settings: &VoiceSettings,
        bend: f32,
        shown: &VoiceState,
        out: &mut [f32],
    ) -> bool {
        let Some(feed) = &mut self.feed else {
            shown.hide();
            return false;
        };
        feed.read(out, self.rate);
        let peak = out.iter().fold(0.0f32, |most, s| most.max(s.abs()));
        self.gate(settings.gate, peak, out);
        self.tuner.process(&settings.tune, out);
        if settings.vocoder.on {
            self.vocoder.process(&settings.vocoder, bend, out);
            // Takes are saved as they are here, so nothing may go over.
            out.iter_mut().for_each(|s| *s = soft_clip(*s));
        }
        shown.show(peak, self.tuner.notes());
        true
    }

    /// Fills both sides with the next frames of the guitar, before its
    /// level: only the gate touches it. False when nothing is plugged in.
    pub fn play_guitar(
        &mut self,
        threshold: f32,
        shown: &VoiceState,
        left: &mut [f32],
        right: &mut [f32],
    ) -> bool {
        let Some(feed) = &mut self.feed else {
            shown.hide();
            return false;
        };
        feed.read_stereo(left, right, self.rate);
        let peak = left
            .iter()
            .chain(right.iter())
            .fold(0.0f32, |most, s| most.max(s.abs()));
        if threshold > VOICE_GATE_OFF {
            let (target, step) = self.gate_moves(threshold, peak, left.len());
            for (l, r) in left.iter_mut().zip(right) {
                self.gate_level += (target - self.gate_level) * step;
                *l *= self.gate_level;
                *r *= self.gate_level;
            }
        } else {
            // Off: the take is exactly what the amp sent.
            self.gate_level = 1.0;
        }
        shown.show(peak, (None, None));
        true
    }

    /// Takes out rumble, and everything while the voice is quieter than the
    /// gate. `peak` is this block's loudest moment.
    fn gate(&mut self, threshold: f32, peak: f32, buf: &mut [f32]) {
        let (target, step) = self.gate_moves(threshold, peak, buf.len());
        for sample in buf {
            self.gate_level += (target - self.gate_level) * step;
            *sample = self.rumble.run(*sample) * self.gate_level;
        }
    }

    /// Where the gate is heading in a block of `frames`, and how much of
    /// the way it goes each frame.
    fn gate_moves(&mut self, threshold: f32, peak: f32, frames: usize) -> (f32, f32) {
        let open_at = if threshold <= VOICE_GATE_OFF {
            0.0
        } else {
            10f32.powf(threshold / 20.0)
        };
        if peak >= open_at || (self.gate_hold > 0 && peak >= open_at * GATE_GRIP) {
            self.gate_hold = (GATE_HOLD * self.rate) as u32;
        } else {
            self.gate_hold = self.gate_hold.saturating_sub(frames as u32);
        }
        let (target, seconds) = if self.gate_hold > 0 {
            (1.0, GATE_OPEN)
        } else {
            (0.0, GATE_CLOSE)
        };
        (target, 1.0 - (-1.0 / (seconds * self.rate)).exp())
    }
}

#[cfg(test)]
mod tests {
    use super::test_voice::{sing, Vowel};
    use super::*;
    use rtrb::RingBuffer;

    const RATE: f32 = 48_000.0;

    fn through(settings: &VoiceSettings, audio: &[f32]) -> Vec<f32> {
        let (mut tx, rx) = RingBuffer::new(audio.len());
        audio.iter().for_each(|&s| tx.push(s).unwrap());
        let mut singer = Singer::new(RATE);
        singer.plug(Some(Box::new(MicFeed::new(rx, 1, RATE as u32))));
        let shown = VoiceState::new();
        let mut out = vec![0.0; audio.len()];
        for block in out.chunks_mut(64) {
            assert!(singer.sing(settings, 0.0, &shown, block));
        }
        out
    }

    fn rms(audio: &[f32]) -> f32 {
        (audio.iter().map(|s| s * s).sum::<f32>() / audio.len() as f32).sqrt()
    }

    #[test]
    fn the_gate_passes_a_voice_and_stops_room_noise() {
        let settings = VoiceSettings::default();
        // Short, so the feed does not trim it as a backlog.
        let voice = sing(Vowel::Ah, 0.4, RATE, |_| 220.0);
        let quiet: Vec<f32> = voice.iter().map(|s| s * 0.002).collect();
        assert!(rms(&through(&settings, &voice)[9_600..14_400]) > 0.05);
        assert!(rms(&through(&settings, &quiet)[9_600..14_400]) < 1e-5);
        let open = VoiceSettings {
            gate: VOICE_GATE_OFF,
            ..settings
        };
        assert!(rms(&through(&open, &quiet)[9_600..14_400]) > 1e-4);
    }

    #[test]
    fn the_note_being_sung_is_shown_and_cleared() {
        let shown = VoiceState::new();
        assert_eq!(shown.notes(), None);
        shown.show(0.5, (Some(57.25), Some(57)));
        assert_eq!(shown.notes(), Some((57.25, 57)));
        assert_eq!(shown.take_peak(), 0.5);
        shown.hide();
        assert_eq!(shown.notes(), None);
    }
}
