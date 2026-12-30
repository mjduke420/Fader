//! The realtime engine. The UI thread owns the project and sends immutable
//! snapshots and transport commands over a lock-free queue; anything the
//! audio thread stops using goes back over a second queue to be freed there.

use crate::fx::FxState;
use crate::sample::Sample;
use crate::singing::{Line, MicFeed, Singer, TakeRecorder, VoiceState, VoiceTake};
use crate::voice::{pan_gains, NoteStart, Voice};
use fader_core::{
    Instrument, Project, MAX_CHANNELS, MAX_MIXER_TRACKS, MIXER_TRACKS, PPQ, ROOT_NOTE,
    TICKS_PER_BAR,
};

mod arp;
mod clips;
mod deck;
mod live;
mod plugins;
mod singing;
mod trigger;

pub use deck::DeckMix;
use deck::{Biquad, DECKS};
use live::Slot;
pub use live::{LiveState, Queued};
pub use plugins::{PluginEvent, PluginEventKind, PluginNode, PluginSlot, MAX_PLUGIN_FRAMES};
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::Arc;
use trigger::{play_note, trigger, Span};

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
    /// The decoded recording of each audio clip, by its place.
    audio: Vec<Option<Arc<Sample>>>,
    /// How much faster each channel's sample is read to stay in time.
    pace: Vec<f32>,
    /// Each channel's arpeggiator, if it is on. The project's own are off,
    /// as its patterns are already spread out.
    arps: Vec<Option<fader_core::Arp>>,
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
        let arps = spread_arps(&mut project);
        let pace = project
            .channels
            .iter()
            .zip(&samples)
            .map(|(channel, sample)| pace(channel, sample.as_deref(), project.bpm))
            .collect();
        let order = project.mixer_order();
        let base = project
            .automation
            .iter()
            .filter_map(|clip| Some((clip.target, project.auto_value(clip.target)?)))
            .collect();
        Self {
            project,
            samples,
            audio: Vec::new(),
            pace,
            arps,
            order,
            base,
        }
    }

    /// With the decoded recording of each audio clip on the playlist.
    /// Stretched copies are played as long as they are; one not stretched
    /// (yet) for the tempo still keeps time, but not its pitch.
    pub fn with_audio(mut self, audio: Vec<Option<Arc<Sample>>>) -> Self {
        self.audio = audio;
        self
    }

    /// The same samples with another version of the project.
    pub fn with_project(self, project: Project) -> Self {
        // This one's patterns may have been spread out already.
        let arps = self.arps;
        let mut made = Self::new(project, self.samples).with_audio(self.audio);
        for (new, old) in made.arps.iter_mut().zip(arps) {
            *new = new.or(old);
        }
        made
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

/// Turns the notes of every channel with its arpeggiator on into the run it
/// plays, and switches it off so that only happens once.
fn spread_arps(project: &mut Project) -> Vec<Option<fader_core::Arp>> {
    let mut arps = Vec::with_capacity(project.channels.len());
    for (index, channel) in project.channels.iter_mut().enumerate() {
        let on = std::mem::take(&mut channel.arp.on);
        let arp = channel.arp;
        arps.push(on.then_some(arp));
        if !on {
            continue;
        }
        for pattern in &mut project.patterns {
            if !pattern.notes(index).is_empty() {
                let run = arp.spread(pattern.notes(index), pattern.ticks());
                *pattern.notes_mut(index) = run;
            }
        }
    }
    arps
}

/// How much faster than its own speed a channel's sample must be read to
/// last as long as it should: for one that follows the tempo, what its copy's
/// stretching has not already done, and its tuning, which should not count.
fn pace(channel: &fader_core::Channel, sample: Option<&Sample>, bpm: f32) -> f32 {
    let (Instrument::Sampler(params), Some(sample)) = (&channel.instrument, sample) else {
        return 1.0;
    };
    let wanted = fader_core::stretch_for(params.follow_bpm, params.tune, bpm);
    if params.follow_bpm <= 0.0 || (sample.stretch - wanted).abs() < 1e-9 {
        return 1.0;
    }
    (sample.stretch / wanted) as f32
}

pub enum Command {
    SetSnapshot(Box<Snapshot>),
    Play,
    Stop,
    SetSongMode(bool),
    /// Live mode: two decks, each looping a whole pattern.
    SetLive(bool),
    /// Live mode: play a whole pattern on a deck from the next launch line,
    /// or stop the deck there with `None`. A one-shot plays once, then the
    /// deck goes back to the loop it was playing (or stops if there was none).
    Launch {
        deck: usize,
        pattern: Option<usize>,
        one_shot: bool,
    },
    /// Live mode: stop both decks at the next launch line.
    StopClips,
    /// Live mode: launched patterns wait for the next multiple of this many
    /// ticks (a beat, a bar, a phrase). A bar to start with.
    SetLaunchGrid(u32),
    /// Live mode: how a deck is mixed (gain, filter and sends).
    SetDeckMix {
        deck: usize,
        mix: DeckMix,
    },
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
    /// Plugs in the microphone (or, with a stereo feed, a guitar), built off
    /// the audio thread, or unplugs it.
    SetMic(Option<Box<MicFeed>>),
    /// Whether the voice is heard as well as recorded.
    SetMonitor(bool),
    /// A key for the vocoder, from the computer keyboard; MIDI keys reach
    /// it by themselves while it is on. `NoteOff` lets go of it.
    VocoderKey {
        pitch: u8,
        vel: u8,
    },
    /// Records the voice from the next line: the top of the pattern, a bar
    /// of the song, or live mode's launch line. Starts the music, with a
    /// lead-in, if it is stopped.
    RecordVoice(Box<VoiceTake>),
    /// Stops recording the voice; the take comes back unfinished.
    CancelVoice,
    /// Plugs in a plugin, started off the audio thread.
    AddPlugin(Box<PluginSlot>),
    /// Unplugs the plugin with this `uid`; it comes back to be shut down.
    RemovePlugin(u64),
}

/// Things the audio thread hands back so they are freed off the audio thread.
pub enum Garbage {
    Snapshot(Box<Snapshot>),
    Sample(Arc<Sample>),
    Fx(Box<FxState>),
    Mic(Box<MicFeed>),
    /// A recorded vocal, finished or cancelled: not garbage, but it comes
    /// back the same way.
    Take(Box<VoiceTake>),
    /// A plugin to be shut down where it was started.
    Plugin(Box<PluginSlot>),
}

/// State shared with the UI through atomics.
pub struct Shared {
    pub playing: AtomicBool,
    /// Playhead in ticks: within the pattern, or within the song in song mode.
    pub tick: AtomicU32,
    /// The rack channel that live MIDI notes play.
    pub selected_channel: AtomicUsize,
    /// What each deck plays in live mode.
    pub live: LiveState,
    /// What the microphone hears and how a take is going.
    pub voice: VoiceState,
    peaks: [AtomicU32; MAX_MIXER_TRACKS],
    deck_peaks: [AtomicU32; DECKS],
}

impl Shared {
    pub fn new() -> Self {
        Self {
            playing: AtomicBool::new(false),
            tick: AtomicU32::new(0),
            selected_channel: AtomicUsize::new(0),
            live: LiveState::new(),
            voice: VoiceState::new(),
            peaks: std::array::from_fn(|_| AtomicU32::new(0)),
            deck_peaks: std::array::from_fn(|_| AtomicU32::new(0)),
        }
    }

    /// The loudest a live deck has been since the last call.
    pub fn take_deck_peak(&self, deck: usize) -> f32 {
        self.deck_peaks
            .get(deck)
            .map_or(0.0, |p| f32::from_bits(p.swap(0, Ordering::Relaxed)))
    }

    /// The loudest level on a mixer track since the last call.
    pub fn take_peak(&self, track: usize) -> f32 {
        self.peaks
            .get(track)
            .map_or(0.0, |p| f32::from_bits(p.swap(0, Ordering::Relaxed)))
    }

    fn raise_deck_peak(&self, deck: usize, peak: f32) {
        if let Some(slot) = self.deck_peaks.get(deck) {
            slot.fetch_max(peak.to_bits(), Ordering::Relaxed);
        }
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
    /// Live mode, which comes before song mode when both are set.
    live: bool,
    /// Live mode's pattern on each deck.
    slots: [Slot; DECKS],
    /// Live mode: ticks between the lines a launched pattern waits for.
    launch_grid: f64,
    /// Live mode: how each deck is mixed, and its filter worked out from that.
    deck_mix: [DeckMix; DECKS],
    deck_filter: [Option<Biquad>; DECKS],
    /// One note of a deck at a time is rendered here before its filter,
    /// gain and sends.
    scratch: Vec<f32>,
    /// Each deck's sends: delay then reverb for deck A, then for deck B.
    sends: Vec<[f32; BLOCK * 2]>,
    /// The send effects, made ready here so the audio thread never allocates.
    #[allow(clippy::vec_box)]
    send_fx: Vec<Box<FxState>>,
    send_settings: [fader_core::TrackFx; 2],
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
    /// Frames into this block that each rack channel's newest note starts,
    /// for duckers triggered by it.
    hits: Vec<Option<u32>>,
    /// Voices started after this age are new since the last block.
    hit_age: u64,
    /// Frames into this block that a beat falls, while playing.
    beat_hit: Option<u32>,
    /// The microphone's gate, pitch corrector and vocoder.
    singer: Singer,
    /// The finished voice of this block in the first, or a guitar's two
    /// sides.
    voice_out: [[f32; BLOCK]; 2],
    monitor: bool,
    take: TakeRecorder,
    /// The line inside this block that a take may start on.
    take_line: Option<Line>,
    /// The song tick the recordings on the playlist carry on from.
    clips_next: Option<f64>,
    /// Keys held for the arpeggiator.
    held: arp::HeldKeys,
    /// Plugins playing channels. Allocated at full size, and boxed, so the
    /// audio thread only moves pointers.
    #[allow(clippy::vec_box)]
    plugins: Vec<Box<PluginSlot>>,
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
            live: false,
            slots: [Slot::default(); DECKS],
            launch_grid: TICKS_PER_BAR as f64,
            deck_mix: [DeckMix::default(); DECKS],
            deck_filter: [None; DECKS],
            scratch: vec![0.0; BLOCK * 2],
            sends: vec![[0.0; BLOCK * 2]; DECKS * 2],
            send_fx: (0..DECKS * 2)
                .map(|_| Box::new(FxState::new(rate)))
                .collect(),
            send_settings: {
                let (echo, room) = deck::send_effects();
                [echo, room]
            },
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
            hits: vec![None; MAX_CHANNELS],
            hit_age: 0,
            beat_hit: None,
            singer: Singer::new(rate),
            voice_out: [[0.0; BLOCK]; 2],
            monitor: true,
            take: TakeRecorder::new(),
            take_line: None,
            clips_next: None,
            held: arp::HeldKeys::default(),
            plugins: Self::plugin_slots(),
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
        if self.live {
            self.publish_live();
        }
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
                let patterns = old.project.patterns.len();
                self.discard(Garbage::Snapshot(old));
                self.fit_live(patterns);
            }
            Command::Play => self.playing = true,
            Command::Stop => {
                self.cancel_take();
                self.playing = false;
                self.pos = 0.0;
                self.rewind_live();
                self.voices
                    .iter_mut()
                    .filter(|v| !v.live)
                    .for_each(|v| v.released = true);
            }
            Command::SetSongMode(on) => {
                if self.song_mode != on {
                    self.song_mode = on;
                    self.cancel_take();
                    self.pos = 0.0;
                }
            }
            Command::SetLive(on) => self.set_live(on),
            Command::Launch {
                deck,
                pattern,
                one_shot,
            } => self.launch(deck, pattern, one_shot),
            Command::SetLaunchGrid(ticks) => self.launch_grid = ticks.max(1) as f64,
            Command::SetDeckMix { deck, mix } => {
                if deck < DECKS {
                    self.deck_mix[deck] = mix;
                    self.deck_filter[deck] = Biquad::for_knob(mix.filter, self.rate);
                }
            }
            Command::StopClips => self.stop_clips(),
            Command::SetPattern(index) => self.pattern = index,
            // Live mode has no place to seek to: every channel keeps its own.
            Command::Seek(tick) if !self.live => {
                self.cancel_take();
                self.pos = tick as f64;
            }
            Command::Seek(_) => {}
            Command::NoteOn {
                channel,
                pitch,
                vel,
            } => {
                let played = self.snap.project.locked_key(channel).nearest(pitch);
                self.key_down(channel, played, pitch, vel);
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
                    deck: None,
                    channel,
                    pitch,
                    src: pitch,
                    vel,
                    pan: 0.0,
                    delay: 0,
                    hold,
                    live: false,
                };
                play_note(
                    &self.snap.project,
                    &mut self.voices,
                    &mut self.age,
                    &note,
                    self.rate,
                );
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
            Command::SetMic(feed) => {
                if feed.is_none() {
                    self.cancel_take();
                    self.singer.vocoder.release_all();
                }
                if let Some(old) = self.singer.plug(feed) {
                    self.discard(Garbage::Mic(old));
                }
            }
            Command::SetMonitor(on) => self.monitor = on,
            Command::VocoderKey { pitch, vel } => self.vocoder_key(pitch, vel),
            Command::RecordVoice(take) => self.record_voice(take),
            Command::CancelVoice => self.cancel_take(),
            Command::AddPlugin(slot) => self.add_plugin(slot),
            Command::RemovePlugin(uid) => self.remove_plugin(uid),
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
            // Pads on the drum channel still play their own sounds.
            0x90 if vel > 0 && !midi_note_is_pad(status) && self.vocoding() => {
                self.vocoder_key(key, vel);
            }
            0x90 if vel > 0 => {
                let (channel, mut pitch) = self.midi_target(status & 0x0F, key);
                if !midi_note_is_pad(status) {
                    pitch = self.snap.project.locked_key(channel).nearest(pitch);
                }
                self.key_down(channel, pitch, key, vel);
            }
            0x80 | 0x90 => self.note_off(key),
            0xE0 => {
                self.plugin_wheel(message);
                let position = (u16::from(vel & 0x7F) << 7) | u16::from(key & 0x7F);
                self.bend = (f32::from(position) - 8192.0) / 8192.0 * BEND_RANGE;
            }
            0xB0 if key == MIDI_MOD_WHEEL => {
                self.plugin_wheel(message);
                self.modulation = f32::from(vel & 0x7F) / 127.0;
            }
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
        self.singer.vocoder.release(key);
        self.held.release(key);
        self.voices
            .iter_mut()
            .filter(|v| v.active && v.live && !v.released && v.src == key)
            .for_each(|v| v.released = true);
    }

    fn process_block(&mut self, out: &mut [f32]) {
        let frames = out.len() / 2;
        let automating = self.playing && self.song_mode && !self.live;
        if automating || self.automated {
            // Automation only moves this thread's own copy of the project.
            // Starting from the user's settings each block keeps a control at
            // rest before its curve begins, on every pass of the song, and
            // puts it back when the song stops.
            self.snap.restore_base();
            self.automated = automating;
        }
        self.beat_hit = None;
        self.take_line = None;
        let song_at = automating.then_some(self.pos);
        // Before the song moves on, to land on the same beats as its notes.
        self.run_arp(frames);
        if self.playing {
            if automating {
                self.snap.project.apply_automation(self.pos);
            }
            self.beat_hit = self.next_multiple(PPQ, frames).0;
            self.find_take_line(frames);
            self.sequence(frames);
        }
        self.collect_hits();
        for bus in &mut self.bus {
            bus[..frames * 2].fill(0.0);
        }
        self.render_clips(frames, song_at);
        self.render_voices(frames);
        self.render_plugins(frames);
        self.render_preview(frames);
        self.render_singer(frames);
        self.mix(out);
    }

    /// Frames into the coming block of `frames` frames that the next multiple
    /// of `every` ticks falls, if it does, and how many ticks away it is.
    /// Loops are whole bars, so wrapping always lands on a beat.
    fn next_multiple(&self, every: u32, frames: usize) -> (Option<u32>, f64) {
        let ticks_per_frame = self.snap.project.bpm as f64 * PPQ as f64 / (60.0 * self.rate as f64);
        let every = f64::from(every);
        let into = self.pos % every;
        let to_line = if into < 1e-6 { 0.0 } else { every - into };
        // Any beat inside this block's span belongs to it, even one that
        // falls between its last frame and the next block's first. One right
        // at the end is the next block's (it sees it as its frame 0).
        if to_line >= frames as f64 * ticks_per_frame - 1e-6 {
            return (None, to_line);
        }
        let frame = (to_line / ticks_per_frame).round() as usize;
        (Some(frame.min(frames - 1) as u32), to_line)
    }

    /// Notes each channel started since the last block, by when in this
    /// block they sound, for duckers that follow a channel.
    fn collect_hits(&mut self) {
        self.hits.fill(None);
        for voice in self
            .voices
            .iter()
            .filter(|v| v.active && v.age > self.hit_age)
        {
            if let Some(hit) = self.hits.get_mut(voice.channel) {
                let at = voice.began();
                *hit = Some(hit.map_or(at, |h| h.min(at)));
            }
        }
        self.hit_age = self.age;
    }

    /// Starts every note whose start falls inside the next `frames` frames,
    /// wrapping at the end of the pattern or song.
    fn sequence(&mut self, frames: usize) {
        if self.live {
            return self.sequence_live(frames);
        }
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
            if self.song_mode {
                for clip in &project.clips {
                    let start = (clip.bar * TICKS_PER_BAR) as f64;
                    let end = start + project.pattern_ticks(clip.pattern) as f64;
                    let (from, to) = (pos.max(start), (pos + span).min(end));
                    if from < to {
                        let span = Span {
                            from: from - start,
                            to: to - start,
                            offset: offset + (from - pos) / ticks_per_frame,
                            ticks_per_frame,
                            rate: self.rate,
                        };
                        trigger(
                            project,
                            &mut self.voices,
                            &mut self.age,
                            clip.pattern,
                            None,
                            span,
                            None,
                        );
                    }
                }
            } else {
                let span = Span {
                    from: pos,
                    to: pos + span,
                    offset,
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
                    None,
                );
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
        let bpm = snap.project.bpm;
        for voice in self.voices.iter_mut().filter(|v| v.active) {
            let Some(channel) = snap.project.channels.get(voice.channel) else {
                voice.active = false;
                continue;
            };
            if matches!(channel.instrument, Instrument::Plugin(_)) {
                continue;
            }
            let sample = snap.samples.get(voice.channel).and_then(|s| s.as_deref());
            // A track whose effect state has not arrived yet plays to the master.
            let track = if channel.mixer_track < tracks {
                channel.mixer_track
            } else {
                0
            };
            let ratio = if voice.live { live_ratio } else { 1.0 };
            let ratio = ratio * snap.pace.get(voice.channel).copied().unwrap_or(1.0);
            let Some(deck) = voice.deck.map(usize::from).filter(|&d| d < DECKS) else {
                let bus = &mut self.bus[track];
                voice.render(
                    channel,
                    sample,
                    self.rate,
                    bpm,
                    ratio,
                    &mut bus[..frames * 2],
                );
                continue;
            };
            // A deck's note: through the deck's filter and gain, then into
            // its insert as usual and out to the deck's sends.
            let scratch = &mut self.scratch[..frames * 2];
            scratch.fill(0.0);
            voice.render(channel, sample, self.rate, bpm, ratio, scratch);
            if let Some(filter) = &self.deck_filter[deck] {
                filter.run(&mut voice.deck_filter, scratch);
            }
            let mix = self.deck_mix[deck];
            let (echo, rest) = self.sends.split_at_mut(deck * 2 + 1);
            let echo = &mut echo[deck * 2];
            let room = &mut rest[0];
            let bus = &mut self.bus[track];
            let mut peak = 0.0f32;
            for i in 0..frames * 2 {
                let sample = scratch[i] * mix.gain;
                peak = peak.max(sample.abs());
                bus[i] += sample;
                echo[i] += sample * mix.delay;
                room[i] += sample * mix.reverb;
            }
            self.shared.raise_deck_peak(deck, peak);
        }
    }

    /// Runs each deck's delay and reverb sends, fully wet, into the master.
    fn mix_sends(&mut self, frames: usize) {
        if !self.live {
            return;
        }
        let bpm = self.snap.project.bpm;
        for (index, send) in self.sends.iter_mut().enumerate() {
            let buf = &mut send[..frames * 2];
            let settings = &self.send_settings[index % 2];
            self.send_fx[index].process(settings, bpm, self.rate, buf);
            for (master, wet) in self.bus[0][..frames * 2].iter_mut().zip(buf.iter()) {
                *master += wet;
            }
            buf.fill(0.0);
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
            let hit = match settings.fx.duck.source {
                None => self.beat_hit,
                Some(channel) => self.hits.get(channel).copied().flatten(),
            };
            self.fx[track].duck(&settings.fx.duck, hit, self.rate, bus);
            self.fx[track].limit(&settings.fx.limiter, self.rate, bus);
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
        self.mix_sends(frames);
        let project = &self.snap.project;
        let master = &mut self.bus[0][..frames * 2];
        let settings = &project.mixer[0];
        self.fx[0].process(&settings.fx, project.bpm, self.rate, master);
        let (left, right) = pan_gains(settings.pan);
        let volume = if settings.mute { 0.0 } else { settings.volume };
        for frame in master.chunks_exact_mut(2) {
            frame[0] *= volume * left;
            frame[1] *= volume * right;
        }
        // After the fader, so the master's ceiling holds however loud it is.
        self.fx[0].limit(&settings.fx.limiter, self.rate, master);
        // A limited master is already under its ceiling: clipping it softly
        // as well would only colour it.
        let finish = if settings.fx.limiter.on {
            |x: f32| x.clamp(-1.0, 1.0)
        } else {
            soft_clip
        };
        let mut peak = 0.0f32;
        for (dst, src) in out.chunks_exact_mut(2).zip(master.chunks_exact(2)) {
            dst[0] = finish(src[0]);
            dst[1] = finish(src[1]);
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

/// Whether a note message comes from a drum pad rather than a key.
pub fn midi_note_is_pad(status: u8) -> bool {
    status & 0x0F == DRUM_MIDI_CHANNEL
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

/// Transparent below the knee, rounding off smoothly towards full scale above it.
pub(crate) fn soft_clip(x: f32) -> f32 {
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
    render_with_plugins(snapshot, rate, song_mode, pattern, tail_seconds, Vec::new()).0
}

/// [`render_offline`] with plugins of its own to play the plugin channels,
/// started at `rate`; gives them back to be shut down.
#[allow(clippy::vec_box)]
pub fn render_with_plugins(
    snapshot: Snapshot,
    rate: u32,
    song_mode: bool,
    pattern: usize,
    tail_seconds: f32,
    plugins: Vec<Box<PluginSlot>>,
) -> (Vec<f32>, Vec<Box<PluginSlot>>) {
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
    engine.plugins = plugins;
    engine.playing = true;
    let mut out = vec![0.0; (body + tail) * 2];
    engine.process(&mut out[..body * 2]);
    engine.playing = false;
    engine.process(&mut out[body * 2..]);
    (out, engine.plugins)
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_arp;
#[cfg(test)]
mod tests_audio;
#[cfg(test)]
mod tests_drums;
#[cfg(test)]
mod tests_plugins;
#[cfg(test)]
mod tests_singing;
