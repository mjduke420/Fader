//! Which keys are held down right now, on the MIDI keyboard or the typing
//! one, and the notes they play, so that the piano roll can light them.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// The computer's keyboard, as a source of notes beside the MIDI channels.
pub const TYPING: u8 = 0xff;

/// A key let go at once still lights for this long, so a quick tap is seen.
const SHORTEST: Duration = Duration::from_millis(120);

/// A key: the MIDI channel it came in on (or [`TYPING`]) and its number.
type Key = (u8, u8);

struct Held {
    channel: usize,
    pitch: u8,
    since: Instant,
    released: bool,
}

#[derive(Default)]
pub struct Keys {
    held: HashMap<Key, Held>,
}

impl Keys {
    /// A key went down and plays `pitch` on a rack channel, which is not
    /// always the key's own note: the scale lock can move it.
    pub fn press(&mut self, source: u8, key: u8, channel: usize, pitch: u8) {
        let held = Held {
            channel,
            pitch,
            since: Instant::now(),
            released: false,
        };
        self.held.insert((source, key), held);
    }

    pub fn release(&mut self, source: u8, key: u8) {
        if let Some(held) = self.held.get_mut(&(source, key)) {
            held.released = true;
        }
        self.held
            .retain(|_, held| !held.released || held.since.elapsed() < SHORTEST);
    }

    /// Lets go of everything, as when the keyboard is unplugged.
    pub fn clear(&mut self) {
        self.held.clear();
    }

    /// Whether a key playing this note on this channel is down.
    pub fn lit(&self, channel: usize, pitch: u8) -> bool {
        self.held.values().any(|held| {
            held.channel == channel
                && held.pitch == pitch
                && (!held.released || held.since.elapsed() < SHORTEST)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait() {
        std::thread::sleep(SHORTEST + Duration::from_millis(10));
    }

    #[test]
    fn a_key_lights_its_note_on_its_channel_until_it_is_let_go() {
        let mut keys = Keys::default();
        keys.press(0, 61, 2, 60);
        assert!(keys.lit(2, 60), "the note it plays");
        assert!(!keys.lit(2, 61), "not the key it is");
        assert!(!keys.lit(1, 60), "not on another channel");
        wait();
        assert!(keys.lit(2, 60), "as long as it is held");
        keys.release(0, 61);
        assert!(!keys.lit(2, 60));
    }

    #[test]
    fn a_quick_tap_is_still_seen() {
        let mut keys = Keys::default();
        keys.press(0, 60, 0, 60);
        keys.release(0, 60);
        assert!(keys.lit(0, 60));
        wait();
        assert!(!keys.lit(0, 60));
    }

    #[test]
    fn two_keys_on_one_note_light_it_until_both_are_up() {
        let mut keys = Keys::default();
        // The scale lock moves both to C; the typing keyboard is apart.
        keys.press(0, 60, 0, 60);
        keys.press(0, 61, 0, 60);
        keys.press(TYPING, 60, 0, 72);
        wait();
        keys.release(0, 60);
        assert!(keys.lit(0, 60));
        keys.release(0, 61);
        assert!(!keys.lit(0, 60));
        assert!(keys.lit(0, 72));
        keys.clear();
        assert!(!keys.lit(0, 72));
    }
}
