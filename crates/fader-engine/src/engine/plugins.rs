//! Channels played by plugins. The engine knows nothing about plugin formats:
//! it hands each plugin its notes and mixes what comes back. Notes are timed
//! by the same voices as every other instrument; here they only turn into
//! note-ons and note-offs.

use super::deck::DECKS;
use super::{Command, Engine, Garbage, BLOCK};
use crate::voice::{pan_gains, Voice};
use fader_core::{Instrument, Project, MAX_CHANNELS};
use std::any::Any;

/// Most events one plugin is sent in a block; far more than 64 voices make.
const MAX_EVENTS: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PluginEventKind {
    NoteOff {
        key: u8,
    },
    /// Velocity from 0 to 1.
    NoteOn {
        key: u8,
        velocity: f32,
    },
    /// A raw MIDI message: the pitch and modulation wheels.
    Midi([u8; 3]),
}

/// Something for a plugin to do, `at` frames into the block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PluginEvent {
    pub at: u32,
    pub kind: PluginEventKind,
}

/// The audio half of a running plugin. Called on the audio thread, so it
/// must not allocate, lock or wait.
pub trait PluginNode: Send {
    /// Plays the next `out.len() / 2` frames (never more than
    /// [`MAX_PLUGIN_FRAMES`]), replacing `out`, interleaved stereo.
    /// `events` are in time order.
    fn process(&mut self, bpm: f32, events: &[PluginEvent], out: &mut [f32]);

    /// Gives the plugin back to whoever made it, to be shut down.
    fn into_any(self: Box<Self>) -> Box<dyn Any>;
}

/// Most frames a plugin is asked for at once.
pub const MAX_PLUGIN_FRAMES: usize = BLOCK;

/// A plugin plugged into the engine, playing the channel whose plugin has
/// the same `uid`. Built off the audio thread, with all the room it needs.
pub struct PluginSlot {
    uid: u64,
    node: Box<dyn PluginNode>,
    /// Keys the plugin has been told are down.
    down: [bool; 128],
    /// How many voices hold each key.
    held: [u8; 128],
    raw: Vec<PluginEvent>,
    events: Vec<PluginEvent>,
    out: Vec<f32>,
    /// Live mode: the deck that last played a note on it. A plugin mixes its
    /// own notes, so all of them go through that deck.
    deck: Option<usize>,
    filter: [f32; 4],
}

impl PluginSlot {
    pub fn new(uid: u64, node: Box<dyn PluginNode>) -> Self {
        Self {
            uid,
            node,
            down: [false; 128],
            held: [0; 128],
            raw: Vec::with_capacity(MAX_EVENTS),
            events: Vec::with_capacity(MAX_EVENTS),
            out: vec![0.0; BLOCK * 2],
            deck: None,
            filter: [0.0; 4],
        }
    }

    pub fn uid(&self) -> u64 {
        self.uid
    }

    pub fn into_node(self) -> Box<dyn PluginNode> {
        self.node
    }

    fn push(events: &mut Vec<PluginEvent>, at: u32, kind: PluginEventKind) {
        if events.len() < events.capacity() {
            events.push(PluginEvent { at, kind });
        }
    }

    /// Turns the block's voice starts and ends in `raw` into what the plugin
    /// is told. Two voices on one key overlap as a restrike: the key goes up
    /// only when the last of them ends.
    fn settle(&mut self) {
        // A voice can vanish without ending: stolen for another note, or its
        // channel changed. Its key must not hang.
        for key in 0..128 {
            if self.down[key] && self.held[key] == 0 {
                self.down[key] = false;
                Self::push(
                    &mut self.events,
                    0,
                    PluginEventKind::NoteOff { key: key as u8 },
                );
            }
        }
        // Ends come before starts on the same frame.
        self.raw.sort_unstable_by_key(|e| {
            let start = matches!(e.kind, PluginEventKind::NoteOn { .. });
            (e.at, start)
        });
        for index in 0..self.raw.len() {
            let event = self.raw[index];
            match event.kind {
                PluginEventKind::NoteOn { key, .. } => {
                    let k = usize::from(key & 127);
                    if self.down[k] {
                        let up = PluginEventKind::NoteOff { key };
                        Self::push(&mut self.events, event.at, up);
                    }
                    self.held[k] = self.held[k].saturating_add(1);
                    self.down[k] = true;
                    Self::push(&mut self.events, event.at, event.kind);
                }
                PluginEventKind::NoteOff { key } => {
                    let k = usize::from(key & 127);
                    self.held[k] = self.held[k].saturating_sub(1);
                    if self.held[k] == 0 && self.down[k] {
                        self.down[k] = false;
                        Self::push(&mut self.events, event.at, event.kind);
                    }
                }
                PluginEventKind::Midi(_) => {}
            }
        }
        self.raw.clear();
    }
}

/// The plugin playing a channel, if one does.
fn channel_uid(project: &Project, channel: usize) -> Option<u64> {
    match &project.channels.get(channel)?.instrument {
        Instrument::Plugin(plugin) => Some(plugin.uid),
        _ => None,
    }
}

impl Engine {
    #[allow(clippy::vec_box)]
    pub(super) fn plugin_slots() -> Vec<Box<PluginSlot>> {
        Vec::with_capacity(MAX_CHANNELS)
    }

    /// Plugs in a plugin, replacing one with the same `uid`.
    pub(super) fn add_plugin(&mut self, slot: Box<PluginSlot>) {
        self.remove_plugin(slot.uid);
        if self.plugins.len() < self.plugins.capacity() {
            self.plugins.push(slot);
        } else {
            self.discard(Garbage::Plugin(slot));
        }
    }

    pub(super) fn remove_plugin(&mut self, uid: u64) {
        if let Some(index) = self.plugins.iter().position(|s| s.uid == uid) {
            let slot = self.plugins.swap_remove(index);
            self.discard(Garbage::Plugin(slot));
        }
    }

    /// Passes a wheel movement to the plugin on the selected channel.
    pub(super) fn plugin_wheel(&mut self, message: [u8; 3]) {
        let selected = self
            .shared
            .selected_channel
            .load(std::sync::atomic::Ordering::Relaxed);
        let Some(uid) = channel_uid(&self.snap.project, selected) else {
            return;
        };
        if let Some(slot) = self.plugins.iter_mut().find(|s| s.uid == uid) {
            // On the first MIDI channel, where its notes are.
            let message = [message[0] & 0xF0, message[1], message[2]];
            PluginSlot::push(&mut slot.events, 0, PluginEventKind::Midi(message));
        }
    }

    /// Plays every plugin channel into its mixer track.
    pub(super) fn render_plugins(&mut self, frames: usize) {
        for slot in &mut self.plugins {
            slot.held = [0; 128];
        }
        let project = &self.snap.project;
        let plugins = &mut self.plugins;
        let mut each_voice =
            |voices: &mut [Voice], f: &mut dyn FnMut(&mut Voice, Option<&mut PluginSlot>)| {
                for voice in voices.iter_mut().filter(|v| v.active) {
                    if let Some(uid) = channel_uid(project, voice.channel) {
                        let slot = plugins.iter_mut().find(|s| s.uid == uid);
                        f(voice, slot.map(|s| &mut **s));
                    }
                }
            };
        // What was already down before this block, then what changes in it.
        each_voice(&mut self.voices, &mut |voice, slot| {
            if let (true, Some(slot)) = (voice.plugin_sounding(), slot) {
                let key = usize::from(voice.pitch & 127);
                slot.held[key] = slot.held[key].saturating_add(1);
            }
        });
        each_voice(&mut self.voices, &mut |voice, slot| {
            let (on, off) = voice.step_plugin(frames as u32);
            let Some(slot) = slot else {
                return;
            };
            let key = voice.pitch & 127;
            if let Some(at) = on {
                let velocity = voice.velocity();
                PluginSlot::push(&mut slot.raw, at, PluginEventKind::NoteOn { key, velocity });
                slot.deck = voice.deck.map(usize::from).filter(|&d| d < DECKS);
            }
            if let Some(at) = off {
                PluginSlot::push(&mut slot.raw, at, PluginEventKind::NoteOff { key });
            }
        });
        for index in 0..self.plugins.len() {
            self.render_plugin(index, frames);
        }
    }

    fn render_plugin(&mut self, index: usize, frames: usize) {
        let slot = &mut *self.plugins[index];
        slot.settle();
        let out = &mut slot.out[..frames * 2];
        slot.node.process(self.snap.project.bpm, &slot.events, out);
        slot.events.clear();
        // One bad number would stay in the effects after it for good.
        if out.iter().any(|x| !x.is_finite()) {
            out.fill(0.0);
        }
        let channels = &self.snap.project.channels;
        let uid = slot.uid;
        let mine = |c: &&fader_core::Channel| matches!(&c.instrument, Instrument::Plugin(p) if p.uid == uid);
        let Some(channel) = channels.iter().find(mine) else {
            return;
        };
        let tracks = self.fx.len().min(self.snap.project.mixer.len());
        let track = if channel.mixer_track < tracks {
            channel.mixer_track
        } else {
            0
        };
        let volume = if channel.mute { 0.0 } else { channel.volume };
        let (left, right) = pan_gains(channel.pan);
        for frame in out.chunks_exact_mut(2) {
            frame[0] *= volume * left;
            frame[1] *= volume * right;
        }
        let bus = &mut self.bus[track][..frames * 2];
        let Some(deck) = slot.deck.filter(|_| self.live) else {
            for (dst, src) in bus.iter_mut().zip(out.iter()) {
                *dst += src;
            }
            return;
        };
        if let Some(filter) = &self.deck_filter[deck] {
            filter.run(&mut slot.filter, out);
        }
        let mix = self.deck_mix[deck];
        let mut peak = 0.0f32;
        for (i, src) in out.iter().enumerate() {
            let sample = src * mix.gain;
            peak = peak.max(sample.abs());
            bus[i] += sample;
            self.sends[deck * 2][i] += sample * mix.delay;
            self.sends[deck * 2 + 1][i] += sample * mix.reverb;
        }
        self.shared.raise_deck_peak(deck, peak);
    }
}

impl Command {
    /// Plugs in the audio half of a plugin for the channel with this `uid`.
    pub fn add_plugin(uid: u64, node: Box<dyn PluginNode>) -> Self {
        Command::AddPlugin(Box::new(PluginSlot::new(uid, node)))
    }
}
