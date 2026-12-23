//! Live mode: two decks, each looping a whole pattern (every channel in it)
//! on its own length. A pattern launched on a deck takes over at the next
//! launch line (a beat, a bar or a phrase) so everything stays in time. The
//! notes a deck plays carry its number, so its filter, gain and sends apply
//! to them alone (see `deck`).

use super::deck::DECKS;
use super::trigger::{trigger, Span};
use super::Engine;
use fader_core::PPQ;
use std::sync::atomic::{AtomicU32, Ordering};

/// How the shared state writes "nothing" and "stop"; a pattern is its index plus one.
const NOTHING: u32 = 0;
const STOP: u32 = u32::MAX;
/// Positions this close to a launch line count as on it.
const ON_THE_LINE: f64 = 1e-6;

/// What a deck does at the next launch line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Queued {
    #[default]
    Nothing,
    Play(usize),
    Stop,
}

/// One deck's place in live mode.
#[derive(Clone, Copy, Default)]
pub struct Slot {
    playing: Option<usize>,
    /// Where on the playhead, in ticks, the pattern began.
    start: f64,
    queued: Queued,
    /// Whether the queued pattern is to play only once.
    queued_once: bool,
    /// The pattern playing now plays only once, then the deck goes back to
    /// `return_to` (or stops).
    one_shot: bool,
    return_to: Option<usize>,
}

/// What each deck is playing and about to play, for the UI to read.
pub struct LiveState {
    playing: [AtomicU32; DECKS],
    queued: [AtomicU32; DECKS],
    /// Where on the playhead each deck's pattern began, in ticks.
    start: [AtomicU32; DECKS],
}

impl LiveState {
    pub(super) fn new() -> Self {
        Self {
            playing: std::array::from_fn(|_| AtomicU32::new(NOTHING)),
            queued: std::array::from_fn(|_| AtomicU32::new(NOTHING)),
            start: std::array::from_fn(|_| AtomicU32::new(0)),
        }
    }

    /// The pattern a deck is looping.
    pub fn playing(&self, deck: usize) -> Option<usize> {
        let code = self.playing.get(deck)?.load(Ordering::Relaxed);
        (code != NOTHING).then(|| code as usize - 1)
    }

    /// What a deck will do at the next launch line.
    pub fn queued(&self, deck: usize) -> Queued {
        match self.queued.get(deck).map(|q| q.load(Ordering::Relaxed)) {
            None | Some(NOTHING) => Queued::Nothing,
            Some(STOP) => Queued::Stop,
            Some(code) => Queued::Play(code as usize - 1),
        }
    }

    /// The playhead tick at which a deck's pattern began.
    pub fn started(&self, deck: usize) -> u32 {
        self.start
            .get(deck)
            .map_or(0, |s| s.load(Ordering::Relaxed))
    }

    fn publish(&self, deck: usize, slot: &Slot) {
        let code = |pattern: usize| pattern as u32 + 1;
        let playing = slot.playing.map_or(NOTHING, code);
        let queued = match slot.queued {
            Queued::Nothing => NOTHING,
            Queued::Play(pattern) => code(pattern),
            Queued::Stop => STOP,
        };
        self.playing[deck].store(playing, Ordering::Relaxed);
        self.queued[deck].store(queued, Ordering::Relaxed);
        self.start[deck].store(slot.start as u32, Ordering::Relaxed);
    }
}

impl Engine {
    pub(super) fn set_live(&mut self, on: bool) {
        if self.live != on {
            self.cancel_take();
            self.live = on;
            self.pos = 0.0;
            self.rewind_live();
            self.release_sequenced(None);
        }
    }

    /// Patterns start from their beginning when the playhead goes back to 0.
    pub(super) fn rewind_live(&mut self) {
        for slot in &mut self.slots {
            slot.start = 0.0;
        }
    }

    /// A new project arrived. Patterns are known by their place, so when the
    /// list got shorter the places no longer mean what they did and both
    /// decks stop.
    pub(super) fn fit_live(&mut self, old_patterns: usize) {
        if self.snap.project.patterns.len() >= old_patterns {
            return;
        }
        let was_playing = self.slots.iter().any(|s| s.playing.is_some());
        self.slots = [Slot::default(); DECKS];
        if was_playing {
            self.release_sequenced(None);
        }
    }

    pub(super) fn publish_live(&self) {
        for (deck, slot) in self.slots.iter().enumerate() {
            self.shared.live.publish(deck, slot);
        }
    }

    /// Plays a pattern on a deck from the next launch line, or stops the
    /// deck there with `None`.
    pub(super) fn launch(&mut self, deck: usize, pattern: Option<usize>, one_shot: bool) {
        if pattern.is_some_and(|p| p >= self.snap.project.patterns.len()) {
            return;
        }
        let Some(slot) = self.slots.get_mut(deck) else {
            return;
        };
        slot.queued = pattern.map_or(Queued::Stop, Queued::Play);
        slot.queued_once = one_shot && pattern.is_some();
        self.launch_at_once_if_stopped(pattern.is_some());
    }

    pub(super) fn stop_clips(&mut self) {
        for slot in &mut self.slots {
            slot.queued = Queued::Stop;
        }
        self.launch_at_once_if_stopped(false);
    }

    /// With nothing playing there is no line to wait for: `start` plays now.
    fn launch_at_once_if_stopped(&mut self, start: bool) {
        if self.playing {
            return;
        }
        self.apply_queued(0.0);
        if start && self.live {
            self.pos = 0.0;
            self.rewind_live();
            self.playing = true;
        }
    }

    /// Carries out what each deck was told to do, at playhead `at`.
    fn apply_queued(&mut self, at: f64) {
        for deck in 0..DECKS {
            let slot = &mut self.slots[deck];
            let next = match slot.queued {
                Queued::Nothing => continue,
                Queued::Play(pattern) => Some(pattern),
                Queued::Stop => None,
            };
            let changed = slot.playing.is_some();
            let one_shot = slot.queued_once && next.is_some();
            // A one-shot goes back to the loop under it; one launched over
            // another one-shot goes back to the same loop.
            let return_to = match (one_shot, slot.one_shot) {
                (false, _) => None,
                (true, true) => slot.return_to,
                (true, false) => slot.playing,
            };
            *slot = Slot {
                playing: next,
                start: at,
                queued: Queued::Nothing,
                queued_once: false,
                one_shot,
                return_to,
            };
            if changed {
                // Let go of the notes the old pattern is still holding.
                self.release_sequenced(Some(deck));
            }
        }
    }

    /// Releases the sequenced notes of one deck, or of everything.
    pub(super) fn release_sequenced(&mut self, deck: Option<usize>) {
        self.voices
            .iter_mut()
            .filter(|v| v.active && !v.live)
            .filter(|v| deck.is_none_or(|d| v.deck == Some(d as u8)))
            .for_each(|v| v.released = true);
    }

    /// Live mode's sequencing: launch line by launch line, each deck looping
    /// its own pattern.
    pub(super) fn sequence_live(&mut self, frames: usize) {
        let line = self.launch_grid;
        let ticks_per_frame = self.snap.project.bpm as f64 * PPQ as f64 / (60.0 * self.rate as f64);
        let mut remaining = frames as f64 * ticks_per_frame;
        let mut offset = 0.0;
        while remaining > 1e-9 {
            let mut into = self.pos % line;
            if line - into < ON_THE_LINE {
                // Only ever forwards, so nothing already played plays again.
                self.pos = (self.pos / line).round() * line;
                into = 0.0;
            }
            if into == 0.0 {
                self.apply_queued(self.pos);
            }
            let span = remaining.min(line - into);
            for deck in 0..DECKS {
                self.play_deck(deck, span, offset, ticks_per_frame);
            }
            // Land exactly on the line, so no pattern's first note slips by.
            self.pos = if span >= line - into {
                ((self.pos / line).floor() + 1.0) * line
            } else {
                self.pos + span
            };
            offset += span / ticks_per_frame;
            remaining -= span;
        }
    }

    /// Starts the notes of one deck's pattern due in the next `span` ticks,
    /// wrapping at the pattern's own length. A one-shot that reaches its end
    /// hands over to the loop it returns to, which starts from its top there.
    fn play_deck(&mut self, deck: usize, span: f64, offset: f64, ticks_per_frame: f64) {
        let (mut left, mut at, mut pos) = (span, offset, self.pos);
        while left > 1e-9 {
            let slot = self.slots[deck];
            let Some(pattern) = slot.playing else {
                return;
            };
            let project = &self.snap.project;
            let Some(len) = project.patterns.get(pattern).map(|p| p.ticks() as f64) else {
                return;
            };
            if len < 1.0 {
                return;
            }
            let elapsed = pos - slot.start;
            if slot.one_shot && elapsed >= len - 1e-9 {
                self.finish_one_shot(deck, slot.start + len);
                continue;
            }
            let mut local = elapsed.rem_euclid(len);
            if len - local < 1e-9 {
                local = 0.0;
            }
            let piece = left.min(len - local);
            let to = if left >= len - local {
                len
            } else {
                local + piece
            };
            let span = Span {
                from: local,
                to,
                offset: at,
                ticks_per_frame,
                rate: self.rate,
            };
            trigger(
                project,
                &mut self.voices,
                &mut self.age,
                pattern,
                None,
                span,
                Some(deck as u8),
            );
            pos += piece;
            at += piece / ticks_per_frame;
            left -= piece;
        }
    }

    /// A one-shot has played through: the deck goes back to its loop from
    /// the top at `at`, or stops. Anything queued still waits for its line.
    fn finish_one_shot(&mut self, deck: usize, at: f64) {
        let slot = self.slots[deck];
        self.slots[deck] = Slot {
            playing: slot.return_to,
            start: at,
            one_shot: false,
            return_to: None,
            ..slot
        };
        self.release_sequenced(Some(deck));
    }
}
