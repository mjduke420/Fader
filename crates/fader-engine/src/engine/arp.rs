//! The arpeggiator for keys played by hand. (A pattern's notes are spread
//! out before they get here; see [`fader_core::arp`].)

use super::Engine;
use crate::engine::trigger::play_note;
use crate::voice::NoteStart;
use fader_core::PPQ;

const MAX_HELD: usize = 16;

/// The keys held down on a channel with its arpeggiator on, lowest first.
#[derive(Default)]
pub(super) struct HeldKeys {
    keys: [Key; MAX_HELD],
    count: usize,
    channel: usize,
    step: u32,
    /// With nothing playing to keep time to: frames to the next note.
    wait: f64,
}

#[derive(Clone, Copy, Default)]
struct Key {
    src: u8,
    pitch: u8,
    vel: u8,
}

impl HeldKeys {
    fn press(&mut self, channel: usize, key: Key) {
        if self.channel != channel {
            self.count = 0;
            self.channel = channel;
        }
        if self.count == 0 {
            (self.step, self.wait) = (0, 0.0);
        }
        self.release(key.src);
        if self.count == MAX_HELD {
            return;
        }
        let held = &self.keys[..self.count];
        let at = held.partition_point(|k| k.pitch <= key.pitch);
        self.keys.copy_within(at..self.count, at + 1);
        self.keys[at] = key;
        self.count += 1;
    }

    pub(super) fn release(&mut self, src: u8) {
        let held = &self.keys[..self.count];
        if let Some(at) = held.iter().position(|k| k.src == src) {
            self.keys.copy_within(at + 1..self.count, at);
            self.count -= 1;
        }
    }
}

impl Engine {
    /// A key went down: plays it, or holds it for the arpeggiator.
    pub(super) fn key_down(&mut self, channel: usize, pitch: u8, src: u8, vel: u8) {
        if self.snap.arps.get(channel).copied().flatten().is_some() {
            return self.held.press(channel, Key { src, pitch, vel });
        }
        self.start_key(channel, Key { src, pitch, vel }, 0, None);
    }

    fn start_key(&mut self, channel: usize, key: Key, delay: u32, hold: Option<u32>) {
        let note = NoteStart {
            deck: None,
            channel,
            pitch: key.pitch,
            src: key.src,
            vel: key.vel,
            pan: 0.0,
            delay,
            hold,
            live: true,
        };
        play_note(
            &self.snap.project,
            &mut self.voices,
            &mut self.age,
            &note,
            self.rate,
        );
    }

    /// Starts the held keys' notes that fall in a block, on the song's beat
    /// while it plays.
    pub(super) fn run_arp(&mut self, frames: usize) {
        let channel = self.held.channel;
        let arp = self.snap.arps.get(channel).copied().flatten();
        let Some(arp) = arp else {
            self.held.count = 0;
            return;
        };
        if self.held.count == 0 {
            return;
        }
        let ticks_per_frame =
            f64::from(self.snap.project.bpm) * f64::from(PPQ) / (60.0 * f64::from(self.rate));
        // A block is far shorter than the fastest rate: one note at most.
        let due = if self.playing && !self.live {
            self.next_multiple(arp.rate, frames).0
        } else {
            let due = (self.held.wait < frames as f64).then_some(self.held.wait as u32);
            if due.is_some() {
                self.held.wait += f64::from(arp.rate) / ticks_per_frame;
            }
            self.held.wait -= frames as f64;
            due
        };
        let Some(delay) = due else {
            return;
        };
        let (index, up) = arp.pick(self.held.count, self.held.step);
        self.held.step = self.held.step.wrapping_add(1);
        let mut key = self.held.keys[index.min(self.held.count - 1)];
        key.pitch = key.pitch.saturating_add(up).min(127);
        let hold = (f64::from(arp.note_ticks()) / ticks_per_frame) as u32;
        self.start_key(channel, key, delay, Some(hold));
    }
}
