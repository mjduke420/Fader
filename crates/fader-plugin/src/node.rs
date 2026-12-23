//! The half of a plugin that runs on the audio thread. Everything it needs
//! is made beforehand, so processing never allocates.

use crate::host::Host;
use clack_host::events::event_types::{
    MidiEvent, NoteOffEvent, NoteOnEvent, ParamValueEvent, TransportEvent, TransportFlags,
};
use clack_host::events::{EventFlags, EventHeader, Match};
use clack_host::prelude::*;
use clack_host::process::{StartedPluginAudioProcessor, StoppedPluginAudioProcessor};
use fader_engine::{PluginEvent, PluginEventKind, PluginNode, MAX_PLUGIN_FRAMES};
use rtrb::Consumer;
use std::any::Any;

/// Events a plugin may be sent, or send back, in one block without the
/// buffers growing.
const EVENTS: usize = 2048;
/// Control changes passed on in one block; the rest wait for the next.
const CHANGES_PER_BLOCK: usize = 256;

type Channels = Vec<Vec<f32>>;

pub(crate) struct Node {
    processor: StartedPluginAudioProcessor<Host>,
    /// Silence for each input, and room for each output, by port.
    inputs: Vec<Channels>,
    outputs: Vec<Channels>,
    in_ports: AudioPorts,
    out_ports: AudioPorts,
    events: EventBuffer,
    replies: EventBuffer,
    changes: Consumer<(ClapId, f64)>,
    midi: bool,
    clock: u64,
}

impl Node {
    pub fn new(
        processor: StartedPluginAudioProcessor<Host>,
        inputs: &[usize],
        outputs: &[usize],
        midi: bool,
        changes: Consumer<(ClapId, f64)>,
    ) -> Self {
        let room = |ports: &[usize]| -> Vec<Channels> {
            ports
                .iter()
                .map(|&channels| vec![vec![0.0; MAX_PLUGIN_FRAMES]; channels])
                .collect()
        };
        Self {
            processor,
            inputs: room(inputs),
            outputs: room(outputs),
            in_ports: AudioPorts::with_capacity(inputs.iter().sum(), inputs.len()),
            out_ports: AudioPorts::with_capacity(outputs.iter().sum(), outputs.len()),
            events: EventBuffer::with_capacity(EVENTS),
            replies: EventBuffer::with_capacity(EVENTS),
            changes,
            midi,
            clock: 0,
        }
    }

    pub fn belongs_to(&self, instance: &PluginInstance<Host>) -> bool {
        self.processor.matches(instance)
    }

    pub fn into_stopped(self) -> StoppedPluginAudioProcessor<Host> {
        self.processor.stop_processing()
    }
}

/// The tempo, which plugins time their echoes and wobbles to.
fn tempo(bpm: f32) -> TransportEvent {
    TransportEvent {
        header: EventHeader::new_core(0, EventFlags::empty()),
        flags: TransportFlags::HAS_TEMPO,
        song_pos_beats: 0.0.into(),
        song_pos_seconds: 0.0.into(),
        tempo: f64::from(bpm),
        tempo_inc: 0.0,
        loop_start_beats: 0.0.into(),
        loop_end_beats: 0.0.into(),
        loop_start_seconds: 0.0.into(),
        loop_end_seconds: 0.0.into(),
        bar_start: 0.0.into(),
        bar_number: 0,
        time_signature_numerator: 4,
        time_signature_denominator: 4,
    }
}

impl PluginNode for Node {
    fn process(&mut self, bpm: f32, events: &[PluginEvent], out: &mut [f32]) {
        let frames = (out.len() / 2).min(MAX_PLUGIN_FRAMES);
        self.events.clear();
        self.replies.clear();
        for _ in 0..CHANGES_PER_BLOCK {
            let Ok((id, value)) = self.changes.pop() else {
                break;
            };
            let everywhere = Pckn::match_all();
            self.events
                .push(&ParamValueEvent::new(0, id, everywhere, value));
        }
        let room = EVENTS - CHANGES_PER_BLOCK;
        for event in events.iter().take(room) {
            let note = |key: u8| Pckn::new(0u16, 0u16, u16::from(key), Match::All);
            match event.kind {
                PluginEventKind::NoteOn { key, velocity } => {
                    self.events
                        .push(&NoteOnEvent::new(event.at, note(key), f64::from(velocity)))
                }
                PluginEventKind::NoteOff { key } => {
                    self.events
                        .push(&NoteOffEvent::new(event.at, note(key), 0.0));
                }
                PluginEventKind::Midi(data) if self.midi => {
                    self.events.push(&MidiEvent::new(event.at, 0, data));
                }
                PluginEventKind::Midi(_) => {}
            }
        }
        let inputs = self
            .in_ports
            .with_input_buffers(self.inputs.iter_mut().map(|port| {
                let channels = port.iter_mut();
                AudioPortBuffer {
                    latency: 0,
                    channels: AudioPortBufferType::f32_input_only(
                        channels.map(|c| InputChannel::constant(&mut c[..frames])),
                    ),
                }
            }));
        let mut outputs = self
            .out_ports
            .with_output_buffers(self.outputs.iter_mut().map(|port| {
                let channels = port.iter_mut();
                AudioPortBuffer {
                    latency: 0,
                    channels: AudioPortBufferType::f32_output_only(
                        channels.map(|c| &mut c[..frames]),
                    ),
                }
            }));
        let played = self.processor.process(
            &inputs,
            &mut outputs,
            &InputEvents::from_buffer(&self.events),
            &mut OutputEvents::from_buffer(&mut self.replies),
            Some(self.clock),
            Some(&tempo(bpm)),
        );
        self.clock += frames as u64;
        if played.is_err() {
            out.fill(0.0);
            return;
        }
        // The first output is the main one; others are copies of its parts.
        let main = &self.outputs[0];
        let (left, right) = (&main[0], main.get(1).unwrap_or(&main[0]));
        for (i, frame) in out.chunks_exact_mut(2).enumerate().take(frames) {
            frame[0] = left[i];
            frame[1] = right[i];
        }
    }

    fn into_any(self: Box<Self>) -> Box<dyn Any> {
        self
    }
}
