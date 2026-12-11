//! Live mode: every rack channel loops a pattern of its own. A pattern is
//! launched on a channel, or a whole row of them at once, and takes over at
//! the next bar so everything stays in time.

use super::trigger::{trigger, Span};
use super::Engine;
use fader_core::{MAX_CHANNELS, PPQ};
use std::sync::atomic::{AtomicU32, Ordering};

/// How the shared state writes "nothing" and "stop"; a pattern is its index plus one.
const NOTHING: u32 = 0;
const STOP: u32 = u32::MAX;
/// Positions this close to a bar line count as on it.
const ON_THE_BAR: f64 = 1e-6;

/// What a channel does at the next bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Queued {
    #[default]
    Nothing,
    Play(usize),
    Stop,
}

/// One channel's place in live mode.
#[derive(Clone, Copy, Default)]
pub struct Slot {
    playing: Option<usize>,
    /// Where on the playhead, in ticks, the pattern began.
    start: f64,
    queued: Queued,
}

/// What each channel is playing and about to play, for the UI to read.
pub struct LiveState {
    playing: Vec<AtomicU32>,
    queued: Vec<AtomicU32>,
}

impl LiveState {
    pub(super) fn new() -> Self {
        let empty = || (0..MAX_CHANNELS).map(|_| AtomicU32::new(NOTHING)).collect();
        Self {
            playing: empty(),
            queued: empty(),
        }
    }

    /// The pattern a channel is looping.
    pub fn playing(&self, channel: usize) -> Option<usize> {
        let code = self.playing.get(channel)?.load(Ordering::Relaxed);
        (code != NOTHING).then(|| code as usize - 1)
    }

    /// What a channel will do at the next bar.
    pub fn queued(&self, channel: usize) -> Queued {
        match self.queued.get(channel).map(|q| q.load(Ordering::Relaxed)) {
            None | Some(NOTHING) => Queued::Nothing,
            Some(STOP) => Queued::Stop,
            Some(code) => Queued::Play(code as usize - 1),
        }
    }

    fn publish(&self, channel: usize, slot: &Slot) {
        let code = |pattern: usize| pattern as u32 + 1;
        let playing = slot.playing.map_or(NOTHING, code);
        let queued = match slot.queued {
            Queued::Nothing => NOTHING,
            Queued::Play(pattern) => code(pattern),
            Queued::Stop => STOP,
        };
        self.playing[channel].store(playing, Ordering::Relaxed);
        self.queued[channel].store(queued, Ordering::Relaxed);
    }
}

impl Engine {
    pub(super) fn set_live(&mut self, on: bool) {
        if self.live != on {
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

    /// A new project arrived. Channels and patterns are known by their place,
    /// so when either list got shorter the places no longer mean what they
    /// did and every channel stops; new channels start with nothing.
    pub(super) fn fit_live(&mut self, old_channels: usize, old_patterns: usize) {
        let project = &self.snap.project;
        let (channels, patterns) = (project.channels.len(), project.patterns.len());
        let from = if channels < old_channels || patterns < old_patterns {
            0
        } else {
            old_channels
        };
        let mut stopped = false;
        for slot in self.slots.iter_mut().skip(from) {
            stopped |= slot.playing.is_some();
            *slot = Slot::default();
        }
        if stopped && from == 0 {
            self.release_sequenced(None);
        }
    }

    pub(super) fn publish_live(&self) {
        let channels = self.snap.project.channels.len();
        for (channel, slot) in self.slots.iter().enumerate().take(channels) {
            self.shared.live.publish(channel, slot);
        }
    }

    pub(super) fn launch(&mut self, channel: usize, pattern: Option<usize>) {
        let project = &self.snap.project;
        if pattern.is_some_and(|p| p >= project.patterns.len()) {
            return;
        }
        let Some(slot) = self.slots.get_mut(channel) else {
            return;
        };
        slot.queued = pattern.map_or(Queued::Stop, Queued::Play);
        self.launch_at_once_if_stopped(pattern.is_some());
    }

    pub(super) fn launch_row(&mut self, pattern: usize) {
        let project = &self.snap.project;
        let Some(notes) = project.patterns.get(pattern) else {
            return;
        };
        let channels = project.channels.len();
        for (channel, slot) in self.slots.iter_mut().enumerate().take(channels) {
            slot.queued = if notes.notes(channel).is_empty() {
                Queued::Stop
            } else {
                Queued::Play(pattern)
            };
        }
        self.launch_at_once_if_stopped(true);
    }

    pub(super) fn stop_clips(&mut self) {
        for slot in &mut self.slots {
            slot.queued = Queued::Stop;
        }
        self.launch_at_once_if_stopped(false);
    }

    /// With nothing playing there is no bar to wait for: `start` plays now.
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

    /// Carries out what every channel was told to do, at playhead `at`.
    fn apply_queued(&mut self, at: f64) {
        for channel in 0..self.slots.len() {
            let slot = &mut self.slots[channel];
            let next = match slot.queued {
                Queued::Nothing => continue,
                Queued::Play(pattern) => Some(pattern),
                Queued::Stop => None,
            };
            let changed = slot.playing.is_some();
            *slot = Slot {
                playing: next,
                start: at,
                queued: Queued::Nothing,
            };
            if changed {
                // Let go of the notes the old pattern is still holding.
                self.release_sequenced(Some(channel));
            }
        }
    }

    /// Releases the sequenced notes of one channel, or of all of them.
    fn release_sequenced(&mut self, channel: Option<usize>) {
        self.voices
            .iter_mut()
            .filter(|v| v.active && !v.live)
            .filter(|v| channel.is_none_or(|c| c == v.channel))
            .for_each(|v| v.released = true);
    }

    /// Live mode's sequencing: launch line by launch line (a bar unless the
    /// grid was changed), each channel looping its own pattern.
    pub(super) fn sequence_live(&mut self, frames: usize) {
        let bar = self.launch_grid;
        let ticks_per_frame = self.snap.project.bpm as f64 * PPQ as f64 / (60.0 * self.rate as f64);
        let mut remaining = frames as f64 * ticks_per_frame;
        let mut offset = 0.0;
        while remaining > 1e-9 {
            let mut into = self.pos % bar;
            if bar - into < ON_THE_BAR {
                // Only ever forwards, so nothing already played plays again.
                self.pos = (self.pos / bar).round() * bar;
                into = 0.0;
            }
            if into == 0.0 {
                self.apply_queued(self.pos);
            }
            let span = remaining.min(bar - into);
            let project = &self.snap.project;
            let channels = project.channels.len();
            for (channel, slot) in self.slots.iter().enumerate().take(channels) {
                let Some(pattern) = slot.playing else {
                    continue;
                };
                let Some(len) = project.patterns.get(pattern).map(|p| p.ticks() as f64) else {
                    continue;
                };
                if len < 1.0 {
                    continue;
                }
                // The pattern loops on its own length, however long the others are.
                let mut local = (self.pos - slot.start).rem_euclid(len);
                let (mut left, mut at) = (span, offset);
                while left > 1e-9 {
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
                        Some(channel),
                        span,
                    );
                    local += piece;
                    at += piece / ticks_per_frame;
                    left -= piece;
                }
            }
            // Land exactly on the bar line, so no pattern's first note slips by.
            self.pos = if span >= bar - into {
                ((self.pos / bar).floor() + 1.0) * bar
            } else {
                self.pos + span
            };
            offset += span / ticks_per_frame;
            remaining -= span;
        }
    }
}
