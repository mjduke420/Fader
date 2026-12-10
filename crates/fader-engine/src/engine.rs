//! The realtime engine. The UI thread owns the project and sends immutable
//! snapshots and transport commands over a lock-free queue; anything the
//! audio thread stops using goes back over a second queue to be freed there.

use crate::fx::FxState;
use crate::sample::Sample;
use crate::voice::{pan_gains, NoteStart, Voice};
use fader_core::{Project, MAX_MIXER_TRACKS, MIXER_TRACKS, PPQ, ROOT_NOTE, TICKS_PER_BAR};
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::Arc;

const MAX_VOICES: usize = 64;
/// Frames per internal processing block.
const BLOCK: usize = 64;
/// MIDI channel 10 (index 9) is the drum channel: its notes from
/// `DRUM_BASE_NOTE` up trigger rack channels by position, like drum pads.
const DRUM_MIDI_CHANNEL: u8 = 9;
const DRUM_BASE_NOTE: u8 = 36;
const QUEUE_SIZE: usize = 256;
/// Level above which the master output is soft-clipped.
const CLIP_KNEE: f32 = 0.8;
/// How far the pitch wheel bends a played note, in semitones each way.
const BEND_RANGE: f32 = 2.0;
/// Vibrato from the modulation wheel: its rate, and its depth in semitones
/// with the wheel fully up.
const VIBRATO_HZ: f32 = 5.5;
const VIBRATO_DEPTH: f32 = 0.4;
const MIDI_MOD_WHEEL: u8 = 1;

/// Everything the audio thread needs to play a project.
pub struct Snapshot {
    project: Project,
    samples: Vec<Option<Arc<Sample>>>,
    /// Inserts in mixing order: each before the track it plays into.
    order: Vec<usize>,
    /// Where every automated control sits when no curve is moving it.
    base: Vec<(fader_core::AutoTarget, f32)>,
}

impl Snapshot {
    /// `samples` holds the decoded sample of each sampler channel, by channel index.
    pub fn new(mut project: Project, mut samples: Vec<Option<Arc<Sample>>>) -> Self {
        project.sanitize();
        samples.resize(project.channels.len(), None);
        let order = project.mixer_order();
        let base = project
            .automation
            .iter()
            .filter_map(|clip| Some((clip.target, project.auto_value(clip.target)?)))
            .collect();
        Self {
            project,
            samples,
            order,
            base,
        }
    }

    /// Puts every automated control back where the user left it.
    fn restore_base(&mut self) {
        for index in 0..self.base.len() {
            let (target, value) = self.base[index];
            self.project.set_auto_value(target, value);
        }
    }

    pub fn project(&self) -> &Project {
        &self.project
    }
}

pub enum Command {
    SetSnapshot(Box<Snapshot>),
    Play,
    Stop,
    SetSongMode(bool),
    SetPattern(usize),
    /// Move the playhead, in ticks.
    Seek(u32),
    NoteOn {
        channel: usize,
        pitch: u8,
        vel: u8,
    },
    /// Releases the live note started by this key.
    NoteOff {
        pitch: u8,
    },
    /// A short audition note that releases itself after `seconds`.
    Tap {
        channel: usize,
        pitch: u8,
        vel: u8,
        seconds: f32,
    },
    Preview(Arc<Sample>),
    StopPreview,
    /// Effect state for one more mixer track, built off the audio thread.
    AddFx(Box<FxState>),
}

/// Things the audio thread hands back so they are freed off the audio thread.
pub enum Garbage {
    Snapshot(Box<Snapshot>),
    Sample(Arc<Sample>),
    Fx(Box<FxState>),
}

/// State shared with the UI through atomics.
pub struct Shared {
    pub playing: AtomicBool,
    /// Playhead in ticks: within the pattern, or within the song in song mode.
    pub tick: AtomicU32,
    /// The rack channel that live MIDI notes play.
    pub selected_channel: AtomicUsize,
    peaks: [AtomicU32; MAX_MIXER_TRACKS],
}

impl Shared {
    pub fn new() -> Self {
        Self {
            playing: AtomicBool::new(false),
            tick: AtomicU32::new(0),
            selected_channel: AtomicUsize::new(0),
            peaks: std::array::from_fn(|_| AtomicU32::new(0)),
        }
    }

    /// The loudest level on a mixer track since the last call.
    pub fn take_peak(&self, track: usize) -> f32 {
        self.peaks
            .get(track)
            .map_or(0.0, |p| f32::from_bits(p.swap(0, Ordering::Relaxed)))
    }

    fn raise_peak(&self, track: usize, peak: f32) {
        // Non-negative floats order the same way as their bit patterns.
        self.peaks[track].fetch_max(peak.to_bits(), Ordering::Relaxed);
    }
}

impl Default for Shared {
    fn default() -> Self {
        Self::new()
    }
}

/// The UI thread's end of the engine's queues.
pub struct EngineHandle {
    pub commands: Producer<Command>,
    /// Raw three-byte MIDI messages, for the lowest-latency path from a keyboard.
    pub midi: Producer<[u8; 3]>,
    pub garbage: Consumer<Garbage>,
    /// The sample rate the engine runs at, for building [`FxState`]s.
    pub rate: f32,
}

struct Preview {
    sample: Arc<Sample>,
    pos: f64,
}

pub struct Engine {
    rate: f32,
    snap: Box<Snapshot>,
    /// True while automation has moved controls away from the user's settings.
    automated: bool,
    commands: Consumer<Command>,
    midi: Consumer<[u8; 3]>,
    garbage: Producer<Garbage>,
    shared: Arc<Shared>,
    playing: bool,
    song_mode: bool,
    pattern: usize,
    /// Playhead in ticks.
    pos: f64,
    voices: Vec<Voice>,
    age: u64,
    preview: Option<Preview>,
    bus: Vec<[f32; BLOCK * 2]>,
    /// One per mixer track that can sound; grows with `Command::AddFx`.
    /// Boxed so a new one arrives ready-made and is not copied or freed here.
    #[allow(clippy::vec_box)]
    fx: Vec<Box<FxState>>,
    /// Pitch wheel position, in semitones.
    bend: f32,
    /// Modulation wheel position, 0 to 1.
    modulation: f32,
    vibrato_phase: f32,
}

impl Engine {
    pub fn new(rate: u32, shared: Arc<Shared>) -> (Engine, EngineHandle) {
        let (command_tx, command_rx) = RingBuffer::new(QUEUE_SIZE);
        let (midi_tx, midi_rx) = RingBuffer::new(QUEUE_SIZE);
        let (garbage_tx, garbage_rx) = RingBuffer::new(QUEUE_SIZE);
        let rate = rate.max(8000) as f32;
        let mut engine = Engine {
            rate,
            snap: Box::new(Snapshot::new(Project::new(), Vec::new())),
            automated: false,
            commands: command_rx,
            midi: midi_rx,
            garbage: garbage_tx,
            shared,
            playing: false,
            song_mode: false,
            pattern: 0,
            pos: 0.0,
            voices: vec![Voice::idle(); MAX_VOICES],
            age: 0,
            preview: None,
            bus: vec![[0.0; BLOCK * 2]; MAX_MIXER_TRACKS],
            fx: Vec::with_capacity(MAX_MIXER_TRACKS),
            bend: 0.0,
            modulation: 0.0,
            vibrato_phase: 0.0,
        };
        engine.grow_fx(MIXER_TRACKS);
        (
            engine,
            EngineHandle {
                commands: command_tx,
                midi: midi_tx,
                garbage: garbage_rx,
                rate,
            },
        )
    }

    /// Allocates effect state until `tracks` mixer tracks have it. Not for
    /// the audio thread: a running engine is grown with `Command::AddFx`.
    pub fn grow_fx(&mut self, tracks: usize) {
        while self.fx.len() < tracks.min(MAX_MIXER_TRACKS) {
            self.fx.push(Box::new(FxState::new(self.rate)));
        }
    }

    /// Fills `out` (interleaved stereo) with the next frames of audio.
    pub fn process(&mut self, out: &mut [f32]) {
        self.drain_queues();
        for block in out.chunks_mut(BLOCK * 2) {
            self.process_block(block);
        }
        self.shared.playing.store(self.playing, Ordering::Relaxed);
        self.shared.tick.store(self.pos as u32, Ordering::Relaxed);
    }

    fn drain_queues(&mut self) {
        while let Ok(command) = self.commands.pop() {
            self.apply(command);
        }
        while let Ok(message) = self.midi.pop() {
            self.midi_message(message);
        }
    }

    fn apply(&mut self, command: Command) {
        match command {
            Command::SetSnapshot(snapshot) => {
                let old = std::mem::replace(&mut self.snap, snapshot);
                self.discard(Garbage::Snapshot(old));
            }
            Command::Play => self.playing = true,
            Command::Stop => {
                self.playing = false;
                self.pos = 0.0;
                self.voices
                    .iter_mut()
                    .filter(|v| !v.live)
                    .for_each(|v| v.released = true);
            }
            Command::SetSongMode(on) => {
                if self.song_mode != on {
                    self.song_mode = on;
                    self.pos = 0.0;
                }
            }
            Command::SetPattern(index) => self.pattern = index,
            Command::Seek(tick) => self.pos = tick as f64,
            Command::NoteOn {
                channel,
                pitch,
                vel,
            } => {
                let note = NoteStart {
                    channel,
                    pitch,
                    src: pitch,
                    vel,
                    delay: 0,
                    hold: None,
                    live: true,
                };
                start_voice(&mut self.voices, &mut self.age, &note);
            }
            Command::NoteOff { pitch } => self.note_off(pitch),
            Command::Tap {
                channel,
                pitch,
                vel,
                seconds,
            } => {
                let hold = Some((seconds.clamp(0.0, 10.0) * self.rate) as u32);
                let note = NoteStart {
                    channel,
                    pitch,
                    src: pitch,
                    vel,
                    delay: 0,
                    hold,
                    live: false,
                };
                start_voice(&mut self.voices, &mut self.age, &note);
            }
            Command::Preview(sample) => {
                if let Some(old) = self.preview.replace(Preview { sample, pos: 0.0 }) {
                    self.discard(Garbage::Sample(old.sample));
                }
            }
            Command::StopPreview => {
                if let Some(old) = self.preview.take() {
                    self.discard(Garbage::Sample(old.sample));
                }
            }
            Command::AddFx(fx) => {
                // The vector was allocated at full size, so this never reallocates.
                if self.fx.len() < MAX_MIXER_TRACKS {
                    self.fx.push(fx);
                } else {
                    self.discard(Garbage::Fx(fx));
                }
            }
        }
    }

    /// Sends something back to the UI thread to be freed.
    fn discard(&mut self, garbage: Garbage) {
        if let Err(rtrb::PushError::Full(garbage)) = self.garbage.push(garbage) {
            // The interface has stalled. Leaking is better than freeing on
            // the audio thread, which could make the sound stutter.
            std::mem::forget(garbage);
        }
    }

    fn midi_message(&mut self, message: [u8; 3]) {
        let [status, key, vel] = message;
        match status & 0xF0 {
            0x90 if vel > 0 => {
                let (channel, pitch) = self.midi_target(status & 0x0F, key);
                let note = NoteStart {
                    channel,
                    pitch,
                    src: key,
                    vel,
                    delay: 0,
                    hold: None,
                    live: true,
                };
                start_voice(&mut self.voices, &mut self.age, &note);
            }
            0x80 | 0x90 => self.note_off(key),
            0xE0 => {
                let position = (u16::from(vel & 0x7F) << 7) | u16::from(key & 0x7F);
                self.bend = (f32::from(position) - 8192.0) / 8192.0 * BEND_RANGE;
            }
            0xB0 if key == MIDI_MOD_WHEEL => self.modulation = f32::from(vel & 0x7F) / 127.0,
            _ => {}
        }
    }

    /// Which rack channel and pitch a MIDI key plays.
    fn midi_target(&self, midi_channel: u8, key: u8) -> (usize, u8) {
        let selected = self.shared.selected_channel.load(Ordering::Relaxed);
        midi_note_target(
            midi_channel,
            key,
            self.snap.project.channels.len(),
            selected,
        )
    }

    fn note_off(&mut self, key: u8) {
        self.voices
            .iter_mut()
            .filter(|v| v.active && v.live && !v.released && v.src == key)
            .for_each(|v| v.released = true);
    }

    fn process_block(&mut self, out: &mut [f32]) {
        let frames = out.len() / 2;
        let automating = self.playing && self.song_mode;
        if automating || self.automated {
            // Automation only moves this thread's own copy of the project.
            // Starting from the user's settings each block keeps a control at
            // rest before its curve begins, on every pass of the song, and
            // puts it back when the song stops.
            self.snap.restore_base();
            self.automated = automating;
        }
        if self.playing {
            if automating {
                self.snap.project.apply_automation(self.pos);
            }
            self.sequence(frames);
        }
        for bus in &mut self.bus {
            bus[..frames * 2].fill(0.0);
        }
        self.render_voices(frames);
        self.render_preview(frames);
        self.mix(out);
    }

    /// Starts every note whose start falls inside the next `frames` frames,
    /// wrapping at the end of the pattern or song.
    fn sequence(&mut self, frames: usize) {
        let project = &self.snap.project;
        let ticks_per_frame = project.bpm as f64 * PPQ as f64 / (60.0 * self.rate as f64);
        let pattern = self.pattern.min(project.patterns.len().saturating_sub(1));
        let loop_len = if self.song_mode {
            project.song_ticks()
        } else {
            project.pattern_ticks(pattern)
        } as f64;
        let mut remaining = frames as f64 * ticks_per_frame;
        let mut offset = 0.0;
        let mut pos = self.pos;
        while remaining > 1e-9 {
            if loop_len - pos < 1e-9 {
                pos = 0.0;
            }
            let span = remaining.min(loop_len - pos);
            let mut trigger = |pattern: usize, from: f64, to: f64, offset: f64| {
                let Some(pattern) = project.patterns.get(pattern) else {
                    return;
                };
                for (channel, notes) in pattern.notes.iter().enumerate() {
                    if project.channels.get(channel).is_none_or(|c| c.mute) {
                        continue;
                    }
                    for n in notes
                        .iter()
                        .filter(|n| (from..to).contains(&(n.start as f64)))
                    {
                        let delay =
                            (offset + (n.start as f64 - from) / ticks_per_frame).round() as u32;
                        let hold = Some((n.len as f64 / ticks_per_frame) as u32);
                        let note = NoteStart {
                            channel,
                            pitch: n.pitch,
                            src: n.pitch,
                            vel: n.vel,
                            delay,
                            hold,
                            live: false,
                        };
                        start_voice(&mut self.voices, &mut self.age, &note);
                    }
                }
            };
            if self.song_mode {
                for clip in &project.clips {
                    let start = (clip.bar * TICKS_PER_BAR) as f64;
                    let end = start + project.pattern_ticks(clip.pattern) as f64;
                    let (from, to) = (pos.max(start), (pos + span).min(end));
                    if from < to {
                        trigger(
                            clip.pattern,
                            from - start,
                            to - start,
                            offset + (from - pos) / ticks_per_frame,
                        );
                    }
                }
            } else {
                trigger(pattern, pos, pos + span, offset);
            }
            pos += span;
            offset += span / ticks_per_frame;
            remaining -= span;
        }
        self.pos = pos;
    }

    fn render_voices(&mut self, frames: usize) {
        let snap = &*self.snap;
        // The wheels move the notes being played by hand, not the sequence.
        self.vibrato_phase = (self.vibrato_phase + VIBRATO_HZ * frames as f32 / self.rate).fract();
        let vibrato = (self.vibrato_phase * std::f32::consts::TAU).sin() * VIBRATO_DEPTH;
        let live_ratio = 2f32.powf((self.bend + self.modulation * vibrato) / 12.0);
        let tracks = self.fx.len().min(snap.project.mixer.len());
        for voice in self.voices.iter_mut().filter(|v| v.active) {
            let Some(channel) = snap.project.channels.get(voice.channel) else {
                voice.active = false;
                continue;
            };
            let sample = snap.samples.get(voice.channel).and_then(|s| s.as_deref());
            // A track whose effect state has not arrived yet plays to the master.
            let track = if channel.mixer_track < tracks {
                channel.mixer_track
            } else {
                0
            };
            let ratio = if voice.live { live_ratio } else { 1.0 };
            let bus = &mut self.bus[track];
            voice.render(channel, sample, self.rate, ratio, &mut bus[..frames * 2]);
        }
    }

    /// Plays the browser's preview sample straight into the master bus.
    fn render_preview(&mut self, frames: usize) {
        let Some(preview) = &mut self.preview else {
            return;
        };
        let step = preview.sample.rate as f64 / self.rate as f64;
        let total = preview.sample.frames();
        let mut finished = false;
        for frame in self.bus[0][..frames * 2].chunks_exact_mut(2) {
            let index = preview.pos as usize;
            if index >= total {
                finished = true;
                break;
            }
            frame[0] += preview.sample.data[index * 2] * 0.8;
            frame[1] += preview.sample.data[index * 2 + 1] * 0.8;
            preview.pos += step;
        }
        if finished {
            if let Some(old) = self.preview.take() {
                self.discard(Garbage::Sample(old.sample));
            }
        }
    }

    /// Runs each insert through its effects into the track it plays into
    /// (sources before destinations), then the master to `out`.
    fn mix(&mut self, out: &mut [f32]) {
        let frames = out.len() / 2;
        let project = &self.snap.project;
        let tracks = self.fx.len().min(project.mixer.len());
        for &track in self.snap.order.iter().filter(|&&t| t < tracks) {
            let settings = &project.mixer[track];
            let output = if settings.output < tracks && settings.output != track {
                settings.output
            } else {
                0
            };
            let (bus, target) = pair_mut(&mut self.bus, track, output);
            let (bus, target) = (&mut bus[..frames * 2], &mut target[..frames * 2]);
            self.fx[track].process(&settings.fx, project.bpm, self.rate, bus);
            let (left, right) = pan_gains(settings.pan);
            let volume = if settings.mute { 0.0 } else { settings.volume };
            let mut peak = 0.0f32;
            for (dst, src) in target.chunks_exact_mut(2).zip(bus.chunks_exact(2)) {
                let (l, r) = (src[0] * volume * left, src[1] * volume * right);
                peak = peak.max(l.abs()).max(r.abs());
                dst[0] += l;
                dst[1] += r;
            }
            self.shared.raise_peak(track, peak);
        }
        let master = &mut self.bus[0][..frames * 2];
        let settings = &project.mixer[0];
        self.fx[0].process(&settings.fx, project.bpm, self.rate, master);
        let (left, right) = pan_gains(settings.pan);
        let volume = if settings.mute { 0.0 } else { settings.volume };
        let mut peak = 0.0f32;
        for (dst, src) in out.chunks_exact_mut(2).zip(master.chunks_exact(2)) {
            dst[0] = soft_clip(src[0] * volume * left);
            dst[1] = soft_clip(src[1] * volume * right);
            peak = peak.max(dst[0].abs()).max(dst[1].abs());
        }
        self.shared.raise_peak(0, peak);
    }
}

/// Two different elements of a slice, both mutable.
fn pair_mut<T>(items: &mut [T], a: usize, b: usize) -> (&mut T, &mut T) {
    debug_assert_ne!(a, b);
    if a < b {
        let (low, high) = items.split_at_mut(b);
        (&mut low[a], &mut high[0])
    } else {
        let (low, high) = items.split_at_mut(a);
        (&mut high[0], &mut low[b])
    }
}

/// Which rack channel and pitch a MIDI key plays. Keys play the selected
/// channel; notes on the drum channel trigger rack channels by position.
pub fn midi_note_target(
    midi_channel: u8,
    key: u8,
    channels: usize,
    selected: usize,
) -> (usize, u8) {
    let pad = key.wrapping_sub(DRUM_BASE_NOTE) as usize;
    if midi_channel == DRUM_MIDI_CHANNEL && key >= DRUM_BASE_NOTE && pad < channels {
        (pad, ROOT_NOTE)
    } else {
        (selected, key)
    }
}

/// Starts a note on a free voice, stealing the oldest when all are busy.
fn start_voice(voices: &mut [Voice], age: &mut u64, note: &NoteStart) {
    *age += 1;
    let slot = voices.iter().position(|v| !v.active).or_else(|| {
        voices
            .iter()
            .enumerate()
            .min_by_key(|(_, v)| v.age)
            .map(|(index, _)| index)
    });
    if let Some(slot) = slot {
        voices[slot].start(note, *age);
    }
}

/// Transparent below the knee, rounding off smoothly towards full scale above it.
fn soft_clip(x: f32) -> f32 {
    let level = x.abs();
    if level <= CLIP_KNEE {
        x
    } else {
        let over = (level - CLIP_KNEE) / (1.0 - CLIP_KNEE);
        x.signum() * (CLIP_KNEE + (1.0 - CLIP_KNEE) * over.tanh())
    }
}

/// Renders a pattern (or the whole song) once, plus a tail for notes and
/// effects to ring out. Returns interleaved stereo.
pub fn render_offline(
    snapshot: Snapshot,
    rate: u32,
    song_mode: bool,
    pattern: usize,
    tail_seconds: f32,
) -> Vec<f32> {
    let (mut engine, _handle) = Engine::new(rate, Arc::new(Shared::new()));
    let project = snapshot.project();
    let ticks = if song_mode {
        project.song_ticks()
    } else {
        project.pattern_ticks(pattern)
    };
    let seconds = ticks as f64 * 60.0 / (project.bpm as f64 * PPQ as f64);
    // One frame short, so the loop does not wrap and retrigger the first notes.
    let body = ((seconds * rate as f64) as usize).saturating_sub(1);
    let tail = (tail_seconds.max(0.0) * rate as f32) as usize;
    engine.grow_fx(project.mixer.len());
    *engine.snap = snapshot;
    engine.song_mode = song_mode;
    engine.pattern = pattern;
    engine.playing = true;
    let mut out = vec![0.0; (body + tail) * 2];
    engine.process(&mut out[..body * 2]);
    engine.playing = false;
    engine.process(&mut out[body * 2..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use fader_core::{Channel, Clip, Note, TICKS_PER_STEP};

    const RATE: u32 = 48_000;

    fn engine_with(project: Project, samples: Vec<Option<Arc<Sample>>>) -> (Engine, EngineHandle) {
        let (mut engine, mut handle) = Engine::new(RATE, Arc::new(Shared::new()));
        handle
            .commands
            .push(Command::SetSnapshot(Box::new(Snapshot::new(
                project, samples,
            ))))
            .ok()
            .unwrap();
        engine.process(&mut [0.0; 2]);
        (engine, handle)
    }

    fn click_sample() -> Arc<Sample> {
        Arc::new(Sample {
            data: vec![1.0; 200],
            rate: RATE,
        })
    }

    fn peak(buf: &[f32]) -> f32 {
        buf.iter().fold(0.0, |m, s| m.max(s.abs()))
    }

    fn first_sound(buf: &[f32]) -> Option<usize> {
        buf.chunks_exact(2).position(|f| f[0].abs() > 1e-4)
    }

    /// 120 bpm so one step is 6000 frames at 48 kHz.
    fn drum_project(steps: &[u32]) -> Project {
        let mut p = Project::new();
        p.bpm = 120.0;
        p.add_channel(Channel::sampler("Click", None));
        for &step in steps {
            p.toggle_step(0, 0, step);
        }
        p
    }

    #[test]
    fn empty_project_renders_silence() {
        let out = render_offline(Snapshot::new(Project::new(), vec![]), RATE, false, 0, 0.1);
        assert_eq!(peak(&out), 0.0);
    }

    #[test]
    fn sampler_step_sounds_at_its_exact_frame() {
        let snap = Snapshot::new(drum_project(&[2]), vec![Some(click_sample())]);
        let out = render_offline(snap, RATE, false, 0, 0.0);
        assert_eq!(first_sound(&out), Some(12_000));
    }

    #[test]
    fn stopped_engine_does_not_sequence() {
        let (mut engine, _handle) = engine_with(drum_project(&[0]), vec![Some(click_sample())]);
        let mut out = vec![0.0; 4096];
        engine.process(&mut out);
        assert_eq!(peak(&out), 0.0);
    }

    #[test]
    fn pattern_loops_and_retriggers() {
        let (mut engine, mut handle) = engine_with(drum_project(&[0]), vec![Some(click_sample())]);
        handle.commands.push(Command::Play).ok().unwrap();
        let bar = 96_000;
        let mut out = vec![0.0; bar * 2 * 2];
        engine.process(&mut out);
        assert_eq!(first_sound(&out[..bar * 2]), Some(0));
        let second = first_sound(&out[bar * 2..]).expect("no retrigger on the second pass");
        assert!(second <= 1, "second pass started at frame {second}");
    }

    #[test]
    fn muted_channel_is_silent() {
        let mut project = drum_project(&[0]);
        project.channels[0].mute = true;
        let out = render_offline(
            Snapshot::new(project, vec![Some(click_sample())]),
            RATE,
            false,
            0,
            0.0,
        );
        assert_eq!(peak(&out), 0.0);
    }

    #[test]
    fn song_mode_plays_clips_at_their_bar() {
        let mut project = drum_project(&[0]);
        project.clips.push(Clip {
            pattern: 0,
            track: 0,
            bar: 1,
        });
        let out = render_offline(
            Snapshot::new(project, vec![Some(click_sample())]),
            RATE,
            true,
            0,
            0.0,
        );
        assert_eq!(first_sound(&out), Some(96_000));
    }

    #[test]
    fn synth_note_sounds_then_releases_to_silence() {
        let mut project = Project::new();
        project.bpm = 120.0;
        project.add_channel(Channel::synth("Lead"));
        project.patterns[0].notes_mut(0).push(Note {
            start: 0,
            len: TICKS_PER_STEP,
            pitch: 60,
            vel: 100,
        });
        let out = render_offline(Snapshot::new(project, vec![]), RATE, false, 0, 3.0);
        assert!(peak(&out[..12_000]) > 0.01);
        assert!(peak(&out[out.len() - 2000..]) < 1e-3);
        assert!(out.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
    }

    #[test]
    fn live_note_holds_until_note_off() {
        let mut project = Project::new();
        project.add_channel(Channel::synth("Lead"));
        let (mut engine, mut handle) = engine_with(project, vec![]);
        handle
            .commands
            .push(Command::NoteOn {
                channel: 0,
                pitch: 64,
                vel: 110,
            })
            .ok()
            .unwrap();
        let mut out = vec![0.0; 48_000];
        engine.process(&mut out);
        assert!(peak(&out[40_000..]) > 0.01, "note should still be held");
        handle
            .commands
            .push(Command::NoteOff { pitch: 64 })
            .ok()
            .unwrap();
        let mut out = vec![0.0; 96_000 * 2];
        engine.process(&mut out);
        assert!(
            peak(&out[out.len() - 2000..]) < 1e-3,
            "note should have released"
        );
    }

    #[test]
    fn midi_keys_play_the_selected_channel_and_drum_pads_play_by_position() {
        let mut project = Project::new();
        project.add_channel(Channel::synth("A"));
        project.add_channel(Channel::synth("B"));
        let (engine, _handle) = engine_with(project, vec![]);
        engine.shared.selected_channel.store(1, Ordering::Relaxed);
        assert_eq!(engine.midi_target(0, 72), (1, 72));
        assert_eq!(engine.midi_target(DRUM_MIDI_CHANNEL, 36), (0, ROOT_NOTE));
        assert_eq!(engine.midi_target(DRUM_MIDI_CHANNEL, 37), (1, ROOT_NOTE));
        assert_eq!(engine.midi_target(DRUM_MIDI_CHANNEL, 60), (1, 60));
    }

    #[test]
    fn raw_midi_note_on_and_off_make_and_end_sound() {
        let mut project = Project::new();
        project.add_channel(Channel::synth("Lead"));
        let (mut engine, mut handle) = engine_with(project, vec![]);
        handle.midi.push([0x90, 60, 100]).unwrap();
        let mut out = vec![0.0; 9600];
        engine.process(&mut out);
        assert!(peak(&out) > 0.01);
        handle.midi.push([0x80, 60, 0]).unwrap();
        let mut out = vec![0.0; 96_000 * 2];
        engine.process(&mut out);
        assert!(peak(&out[out.len() - 2000..]) < 1e-3);
    }

    #[test]
    fn replaced_snapshot_comes_back_as_garbage() {
        let (mut engine, mut handle) = engine_with(Project::new(), vec![]);
        while handle.garbage.pop().is_ok() {}
        handle
            .commands
            .push(Command::SetSnapshot(Box::new(Snapshot::new(
                Project::new(),
                vec![],
            ))))
            .ok()
            .unwrap();
        engine.process(&mut [0.0; 2]);
        assert!(matches!(handle.garbage.pop(), Ok(Garbage::Snapshot(_))));
    }

    #[test]
    fn preview_plays_and_finishes() {
        let (mut engine, mut handle) = engine_with(Project::new(), vec![]);
        handle
            .commands
            .push(Command::Preview(click_sample()))
            .ok()
            .unwrap();
        let mut out = vec![0.0; 2000];
        engine.process(&mut out);
        assert!(peak(&out[..100]) > 0.1);
        assert_eq!(peak(&out[1000..]), 0.0);
        assert!(engine.preview.is_none());
    }

    #[test]
    fn voice_stealing_never_exceeds_the_pool() {
        let mut project = Project::new();
        project.add_channel(Channel::synth("Lead"));
        let (mut engine, mut handle) = engine_with(project, vec![]);
        for pitch in 0..100u8 {
            handle
                .commands
                .push(Command::NoteOn {
                    channel: 0,
                    pitch,
                    vel: 100,
                })
                .ok()
                .unwrap();
        }
        engine.process(&mut [0.0; 256]);
        assert_eq!(
            engine.voices.iter().filter(|v| v.active).count(),
            MAX_VOICES
        );
    }

    #[test]
    fn soft_clip_is_transparent_when_quiet_and_bounded_when_loud() {
        assert_eq!(soft_clip(0.5), 0.5);
        assert!(soft_clip(10.0) <= 1.0);
        assert!(soft_clip(-10.0) >= -1.0);
    }

    fn render_peak(project: Project) -> f32 {
        let snap = Snapshot::new(project, vec![Some(click_sample())]);
        peak(&render_offline(snap, RATE, false, 0, 0.0))
    }

    #[test]
    fn a_track_routed_into_another_is_heard_through_it() {
        let mut project = drum_project(&[0]);
        project.channels[0].mixer_track = 1;
        assert!(project.route_track(1, 2));
        assert!(render_peak(project.clone()) > 0.1);
        project.mixer[2].mute = true;
        assert_eq!(render_peak(project), 0.0);
    }

    #[test]
    fn routing_works_whichever_track_comes_first() {
        let mut project = drum_project(&[0]);
        project.channels[0].mixer_track = 6;
        assert!(project.route_track(6, 3));
        assert!(project.route_track(3, 8));
        assert!(render_peak(project.clone()) > 0.1);
        project.mixer[8].mute = true;
        assert_eq!(render_peak(project), 0.0);
    }

    #[test]
    fn the_hundredth_insert_sounds() {
        let mut project = drum_project(&[0]);
        while project.add_mixer_track().is_some() {}
        project.channels[0].mixer_track = MAX_MIXER_TRACKS - 1;
        assert!(render_peak(project) > 0.1);
    }

    #[test]
    fn a_new_track_plays_to_the_master_until_its_effects_arrive() {
        let mut project = drum_project(&[0]);
        let track = project.add_mixer_track().unwrap();
        project.channels[0].mixer_track = track;
        let (mut engine, mut handle) = engine_with(project, vec![Some(click_sample())]);
        handle.commands.push(Command::Play).ok().unwrap();
        let mut out = vec![0.0; 1024];
        engine.process(&mut out);
        assert!(peak(&out) > 0.1);
        let fx = Box::new(FxState::new(handle.rate));
        handle.commands.push(Command::AddFx(fx)).ok().unwrap();
        engine.process(&mut out);
        assert_eq!(engine.fx.len(), MIXER_TRACKS + 1);
    }

    #[test]
    fn pitch_and_modulation_wheels_are_read_from_midi() {
        let (mut engine, mut handle) = engine_with(Project::new(), vec![]);
        handle.midi.push([0xE0, 0x7F, 0x7F]).unwrap();
        handle.midi.push([0xB0, MIDI_MOD_WHEEL, 127]).unwrap();
        engine.process(&mut [0.0; 2]);
        assert!((engine.bend - BEND_RANGE).abs() < 0.01);
        assert_eq!(engine.modulation, 1.0);
        handle.midi.push([0xE0, 0x00, 0x40]).unwrap();
        engine.process(&mut [0.0; 2]);
        assert_eq!(engine.bend, 0.0);
    }

    #[test]
    fn pitch_wheel_bends_a_held_note_but_not_the_sequence() {
        let mut project = Project::new();
        project.add_channel(Channel::synth("Synth"));
        let crossings = |bend: Option<[u8; 3]>| {
            let (mut engine, mut handle) = engine_with(project.clone(), vec![]);
            if let Some(bend) = bend {
                handle.midi.push(bend).unwrap();
            }
            handle.midi.push([0x90, 69, 100]).unwrap();
            let mut out = vec![0.0; RATE as usize];
            engine.process(&mut out);
            out.chunks_exact(2)
                .zip(out.chunks_exact(2).skip(1))
                .filter(|(a, b)| a[0] <= 0.0 && b[0] > 0.0)
                .count()
        };
        let plain = crossings(None);
        let bent = crossings(Some([0xE0, 0x7F, 0x7F]));
        assert!(bent > plain, "bent {bent} crossings, plain {plain}");
    }

    #[test]
    fn automation_moves_a_control_as_the_song_plays() {
        use fader_core::{AutoPoint, AutoTarget, AutomationClip};
        let mut project = drum_project(&[0, 8]);
        project.clips.push(Clip {
            pattern: 0,
            track: 0,
            bar: 0,
        });
        let silence = |tick| AutoPoint { tick, value: 0.0 };
        project.automation.push(AutomationClip {
            target: AutoTarget::ChannelVolume(0),
            track: 1,
            bar: 0,
            bars: 1,
            points: vec![
                AutoPoint {
                    tick: 0,
                    value: 0.8,
                },
                silence(4 * TICKS_PER_STEP),
            ],
        });
        let snapshot =
            |project: &Project| Snapshot::new(project.clone(), vec![Some(click_sample())]);
        let song = render_offline(snapshot(&project), RATE, true, 0, 0.0);
        let half = song.len() / 2;
        assert!(
            peak(&song[..half]) > 0.1,
            "the first hit plays at full volume"
        );
        assert_eq!(peak(&song[half..]), 0.0, "the second is faded out");
        let pattern = render_offline(snapshot(&project), RATE, false, 0, 0.0);
        assert!(
            peak(&pattern[half..]) > 0.1,
            "pattern mode ignores the song's curves"
        );
    }

    #[test]
    fn automated_controls_go_back_to_their_setting_when_the_song_stops() {
        use fader_core::{AutoPoint, AutoTarget, AutomationClip};
        let mut project = drum_project(&[0]);
        project.clips.push(Clip {
            pattern: 0,
            track: 0,
            bar: 0,
        });
        project.automation.push(AutomationClip {
            target: AutoTarget::ChannelVolume(0),
            track: 1,
            bar: 0,
            bars: 1,
            points: vec![AutoPoint {
                tick: 0,
                value: 0.0,
            }],
        });
        let (mut engine, mut handle) = engine_with(project, vec![Some(click_sample())]);
        let mut send = |command| handle.commands.push(command).ok().unwrap();
        send(Command::SetSongMode(true));
        send(Command::Play);
        let mut out = vec![0.0; 4_800];
        engine.process(&mut out);
        assert_eq!(peak(&out), 0.0, "the curve holds the channel silent");
        send(Command::Stop);
        send(Command::SetSongMode(false));
        send(Command::Seek(0));
        send(Command::Play);
        let mut out = vec![0.0; 4_800];
        engine.process(&mut out);
        assert!(
            peak(&out) > 0.1,
            "the pattern plays at the channel's own volume"
        );
    }
}
