//! Application state and the per-frame loop. The UI thread owns the project;
//! whenever it changes, a snapshot is sent to the audio engine.

use crate::audio::{self, AudioOut};
use crate::browser::BrowserState;
use crate::config::Config;
use crate::piano_roll::PianoState;
use crate::playlist::PlaylistState;
use crate::{browser, input, mixer, panels, piano_roll, playlist, rack, theme, toolbar};
use eframe::egui;
use fader_core::library;
use fader_core::{
    Channel, Clip, Instrument, Note, Project, MAX_MIXER_TRACKS, MIXER_TRACKS, PPQ, TICKS_PER_STEP,
};
use fader_engine::{
    render_offline, write_wav, Command, FxState, Garbage, Sample, Shared, Snapshot,
};
use fader_midi::{
    pad_action, pad_hit, shift_message, DawLink, MidiHub, PadAction, PadMode, PadState, Target,
};
use rtrb::{Consumer, Producer};
use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const UNDO_LIMIT: usize = 100;
const PROJECT_EXTENSION: &str = "fader";
/// Largest project file that will be opened.
const MAX_PROJECT_BYTES: u64 = 50 * 1024 * 1024;
const EXPORT_RATE: u32 = 44_100;
const EXPORT_TAIL_SECONDS: f32 = 2.0;
/// Longer songs are refused: the render runs on the UI thread, in memory.
const EXPORT_MAX_SECONDS: f64 = 30.0 * 60.0;
/// Frames to wait before taking a `--screenshot`, so the layout has settled.
const SCREENSHOT_AFTER_FRAMES: u32 = 30;
/// Recent MIDI messages kept for the MIDI window.
const MONITOR_LINES: usize = 10;

/// What the MIDI thread tells the interface.
pub enum MidiEvent {
    /// Every message as it arrived, for the monitor and the log.
    Seen {
        daw: bool,
        message: [u8; 3],
    },
    /// A message to act on: a key, a knob, a button, or a note a pad plays.
    Message {
        daw: bool,
        message: [u8; 3],
    },
    PadMode(PadMode),
    /// A pad asked to toggle a step of the selected channel.
    Step(usize),
}

/// What the interface is showing; not part of the saved project.
pub struct View {
    pub selected: usize,
    pub pattern: usize,
    pub song_mode: bool,
    pub recording: bool,
    pub show_rack: bool,
    pub show_piano: bool,
    pub show_mixer: bool,
    pub show_channel: bool,
    pub show_midi: bool,
    pub mixer_selected: usize,
    pub status: String,
}

/// A key being held while recording.
pub struct HeldNote {
    pub channel: usize,
    pub pitch: u8,
    pub vel: u8,
    pub start: u32,
}

struct Screenshot {
    path: PathBuf,
    frames: u32,
}

pub struct FaderApp {
    pub project: Project,
    pub view: View,
    pub config: Config,
    pub shared: Arc<Shared>,
    pub audio_status: String,
    pub midi: MidiHub,
    /// The target waiting for a control to be moved (MIDI learn).
    pub learn: Option<Target>,
    pub path: Option<PathBuf>,
    pub browser: BrowserState,
    pub piano: PianoState,
    pub playlist: PlaylistState,
    pub peaks: Vec<f32>,
    pub held: HashMap<u8, HeldNote>,
    pub midi_rx: Receiver<MidiEvent>,
    pub pads: Arc<PadState>,
    /// The FLkey's DAW port, when DAW mode is on. Dropping it turns it off.
    pub daw_link: Option<DawLink>,
    /// The latest MIDI messages, newest last.
    pub monitor: VecDeque<String>,
    midi_log: Option<std::fs::File>,
    midi_tx: Sender<MidiEvent>,
    /// The engine's sample rate, and how many mixer tracks it has effect
    /// state for; more is sent as the mixer grows.
    fx_rate: f32,
    fx_sent: usize,
    midi_ring: Arc<Mutex<Producer<[u8; 3]>>>,
    commands: Producer<Command>,
    garbage: Consumer<Garbage>,
    _audio: Option<AudioOut>,
    samples: HashMap<PathBuf, Option<Arc<Sample>>>,
    sent_project: Option<Project>,
    sent_transport: Option<(bool, usize)>,
    committed: Project,
    undo: Vec<Project>,
    redo: Vec<Project>,
    screenshot: Option<Screenshot>,
}

impl FaderApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        screenshot: Option<PathBuf>,
        midi_log: Option<PathBuf>,
    ) -> Self {
        theme::apply(&cc.egui_ctx);
        let config = Config::load();
        let shared = Arc::new(Shared::new());
        let (audio, handle) = audio::start(shared.clone());
        let (audio, audio_status) = match audio {
            Ok(out) => {
                let status = format!("{} · {} Hz", out.device, out.rate);
                (Some(out), status)
            }
            Err(e) => (None, format!("No audio: {e}")),
        };
        let (midi_tx, midi_rx) = channel();
        let (midi_log, log_error) = match midi_log.map(std::fs::File::create) {
            Some(Ok(file)) => (Some(file), None),
            Some(Err(e)) => (None, Some(format!("could not write the MIDI log: {e}"))),
            None => (None, None),
        };
        let project = starter_project(&config.library_dirs);
        let status = if config.library_dirs.is_empty() {
            "No sample library found. Use File > Add sample folder.".to_string()
        } else {
            "Ready. Space plays; the computer keyboard and MIDI keys play the selected channel."
                .to_string()
        };
        let mut app = Self {
            committed: project.clone(),
            project,
            view: View {
                selected: 0,
                pattern: 0,
                song_mode: false,
                recording: false,
                show_rack: true,
                show_piano: true,
                show_mixer: true,
                show_channel: false,
                show_midi: false,
                mixer_selected: 0,
                status,
            },
            config,
            shared,
            audio_status,
            midi: MidiHub::empty(),
            learn: None,
            path: None,
            browser: BrowserState::default(),
            piano: PianoState::default(),
            playlist: PlaylistState::default(),
            peaks: vec![0.0; MAX_MIXER_TRACKS],
            held: HashMap::new(),
            midi_rx,
            pads: Arc::new(PadState::default()),
            daw_link: None,
            monitor: VecDeque::new(),
            midi_log,
            midi_tx,
            fx_rate: handle.rate,
            fx_sent: MIXER_TRACKS,
            midi_ring: Arc::new(Mutex::new(handle.midi)),
            commands: handle.commands,
            garbage: handle.garbage,
            _audio: audio,
            samples: HashMap::new(),
            sent_project: None,
            sent_transport: None,
            undo: Vec::new(),
            redo: Vec::new(),
            screenshot: screenshot.map(|path| Screenshot { path, frames: 0 }),
        };
        app.connect_midi();
        if let Some(error) = log_error {
            app.view.status = error;
        }
        app
    }

    /// Opens every MIDI input. Notes go straight to the engine from the MIDI
    /// thread for low latency, and to the UI for recording and MIDI learn.
    pub fn connect_midi(&mut self) {
        let ring = self.midi_ring.clone();
        let to_ui = self.midi_tx.clone();
        let pads = self.pads.clone();
        self.midi = MidiHub::empty();
        self.daw_link = None;
        self.midi = MidiHub::connect_all(move |daw, message| {
            let play = |message: [u8; 3]| {
                if let Ok(mut ring) = ring.lock() {
                    let _ = ring.push(message);
                }
            };
            let _ = to_ui.send(MidiEvent::Seen { daw, message });
            if let Some(held) = shift_message(message) {
                pads.set_shift(held);
            } else if let Some((pad, velocity)) = pad_hit(daw, message) {
                match pad_action(pads.mode(), pads.shift(), pad, velocity) {
                    PadAction::Play(message) => {
                        play(message);
                        let _ = to_ui.send(MidiEvent::Message {
                            daw: false,
                            message,
                        });
                    }
                    PadAction::SwitchMode(mode) => {
                        pads.set_mode(mode);
                        let _ = to_ui.send(MidiEvent::PadMode(mode));
                    }
                    PadAction::Step(pad) => {
                        let _ = to_ui.send(MidiEvent::Step(pad));
                    }
                    PadAction::Nothing => {}
                }
            } else {
                // The DAW port carries buttons, never notes to play.
                if !daw {
                    play(message);
                }
                let _ = to_ui.send(MidiEvent::Message { daw, message });
            }
        });
        if let Some(error) = self.midi.errors.first() {
            self.view.status = error.clone();
        }
        if self.config.flkey_daw_mode {
            match DawLink::open() {
                Ok(link) => self.daw_link = link,
                Err(e) => self.view.status = format!("FLkey DAW mode failed: {e}"),
            }
        }
        let ports = format!("ports: {}", self.midi.ports.join(" | "));
        self.log_midi(&ports);
    }

    /// Adds a line to the MIDI monitor and, when asked for, the log file.
    fn log_midi(&mut self, line: &str) {
        if let Some(file) = &mut self.midi_log {
            let _ = writeln!(file, "{line}");
        }
        self.monitor.push_back(line.to_string());
        while self.monitor.len() > MONITOR_LINES {
            self.monitor.pop_front();
        }
    }

    pub fn midi_seen(&mut self, daw: bool, message: [u8; 3]) {
        let port = if daw { "DAW " } else { "MIDI" };
        let [status, first, second] = message;
        self.log_midi(&format!(
            "{port}  {status:02X} {first:02X} {second:02X}   ch {:<2} {first:>3} {second:>3}",
            (status & 0x0F) + 1
        ));
    }

    /// Switches what the pads do, and brings up the window they then work on.
    pub fn set_pad_mode(&mut self, mode: PadMode) {
        self.pads.set_mode(mode);
        match mode {
            PadMode::Rack | PadMode::Sequencer => self.view.show_rack = true,
            PadMode::Instrument => self.view.show_channel = true,
        }
        self.view.status = match mode {
            PadMode::Rack => "Pads: channel rack. Each pad plays a channel.",
            PadMode::Instrument => "Pads: instrument. The pads play the selected channel.",
            PadMode::Sequencer => "Pads: sequencer. The pads switch the selected channel's steps.",
        }
        .to_string();
    }

    pub fn send(&mut self, command: Command) {
        if self.commands.push(command).is_err() {
            self.view.status = "The audio engine is not responding.".to_string();
        }
    }

    pub fn is_playing(&self) -> bool {
        self.shared.playing.load(Ordering::Relaxed)
    }

    pub fn play(&mut self) {
        self.send(Command::Play);
    }

    pub fn stop(&mut self) {
        self.send(Command::Stop);
        self.held.clear();
    }

    pub fn toggle_play(&mut self) {
        if self.is_playing() {
            self.stop();
        } else {
            self.play();
        }
    }

    /// A short audition note on a channel.
    pub fn tap(&mut self, channel: usize, pitch: u8) {
        self.send(Command::Tap {
            channel,
            pitch,
            vel: 100,
            seconds: 0.25,
        });
    }

    /// The decoded sample for a path, loading it on first use. Failures are
    /// remembered so a missing file is not retried every frame.
    pub fn sample(&mut self, path: &Path) -> Option<Arc<Sample>> {
        if let Some(cached) = self.samples.get(path) {
            return cached.clone();
        }
        let loaded = match library::resolve_sample(path, &self.config.library_dirs) {
            Some(found) => match Sample::load(&found) {
                Ok(sample) => Some(Arc::new(sample)),
                Err(e) => {
                    self.view.status = e;
                    None
                }
            },
            None => {
                self.view.status = format!("Sample not found: {}", path.display());
                None
            }
        };
        self.samples.insert(path.to_path_buf(), loaded.clone());
        loaded
    }

    pub fn preview(&mut self, path: &Path) {
        if let Some(sample) = self.sample(path) {
            self.send(Command::Preview(sample));
        }
    }

    pub fn add_sampler_channel(&mut self, path: &Path) {
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Sampler".into());
        self.view.selected = self
            .project
            .add_channel(Channel::sampler(name, Some(path.to_path_buf())));
    }

    /// Loads a sample into the selected channel if it is a sampler.
    pub fn load_into_selected(&mut self, path: &Path) {
        match self
            .project
            .channels
            .get_mut(self.view.selected)
            .map(|c| &mut c.instrument)
        {
            Some(Instrument::Sampler(params)) => params.path = Some(path.to_path_buf()),
            _ => self.view.status = "Select a sampler channel first.".to_string(),
        }
    }

    pub fn add_library_folder(&mut self) {
        let Some(dir) = rfd::FileDialog::new()
            .set_title("Add sample folder")
            .pick_folder()
        else {
            return;
        };
        if !self.config.library_dirs.contains(&dir) {
            self.config.library_dirs.push(dir);
        }
        // Samples that were missing may be found in the new folder.
        self.samples.retain(|_, sample| sample.is_some());
        self.sent_project = None;
        self.browser = BrowserState::default();
        self.save_config();
    }

    pub fn save_config(&mut self) {
        if let Err(e) = self.config.save() {
            self.view.status = e;
        }
    }

    pub fn new_project(&mut self) {
        let project = starter_project(&self.config.library_dirs);
        self.replace_project(project, None);
        self.view.status = "New project.".to_string();
    }

    fn replace_project(&mut self, project: Project, path: Option<PathBuf>) {
        self.stop();
        self.committed = project.clone();
        self.project = project;
        self.path = path;
        self.undo.clear();
        self.redo.clear();
        self.view.selected = 0;
        self.view.pattern = 0;
    }

    pub fn open(&mut self) {
        let dialog = rfd::FileDialog::new().add_filter("Fader project", &[PROJECT_EXTENSION]);
        let Some(path) = dialog.pick_file() else {
            return;
        };
        match read_project(&path) {
            Ok(project) => {
                self.view.status = format!("Opened {}", path.display());
                self.replace_project(project, Some(path));
            }
            Err(e) => self.view.status = e,
        }
    }

    pub fn save(&mut self) {
        match self.path.clone() {
            Some(path) => self.write_project(&path),
            None => self.save_as(),
        }
    }

    pub fn save_as(&mut self) {
        let dialog = rfd::FileDialog::new()
            .add_filter("Fader project", &[PROJECT_EXTENSION])
            .set_file_name(format!("song.{PROJECT_EXTENSION}"));
        let Some(mut path) = dialog.save_file() else {
            return;
        };
        if path.extension().is_none() {
            path.set_extension(PROJECT_EXTENSION);
        }
        self.write_project(&path);
        self.path = Some(path);
    }

    fn write_project(&mut self, path: &Path) {
        let result = self.project.to_json().and_then(|json| {
            std::fs::write(path, json)
                .map_err(|e| format!("could not save {}: {e}", path.display()))
        });
        self.view.status = match result {
            Ok(()) => format!("Saved {}", path.display()),
            Err(e) => e,
        };
    }

    /// Renders the current pattern, or the whole song in song mode, to a WAV file.
    pub fn export_wav(&mut self) {
        let dialog = rfd::FileDialog::new()
            .add_filter("WAV audio", &["wav"])
            .set_file_name("song.wav");
        let Some(mut path) = dialog.save_file() else {
            return;
        };
        if path.extension().is_none() {
            path.set_extension("wav");
        }
        let ticks = if self.view.song_mode {
            self.project.song_ticks()
        } else {
            self.project.pattern_ticks(self.view.pattern)
        };
        let seconds = f64::from(ticks) * 60.0 / (f64::from(self.project.bpm) * f64::from(PPQ));
        if seconds > EXPORT_MAX_SECONDS {
            self.view.status = "The song is longer than 30 minutes, too long to export".to_string();
            return;
        }
        let snapshot = self.snapshot();
        let audio = render_offline(
            snapshot,
            EXPORT_RATE,
            self.view.song_mode,
            self.view.pattern,
            EXPORT_TAIL_SECONDS,
        );
        self.view.status = match write_wav(&path, &audio, EXPORT_RATE) {
            Ok(()) => format!("Exported {}", path.display()),
            Err(e) => e,
        };
    }

    fn snapshot(&mut self) -> Snapshot {
        let paths: Vec<Option<PathBuf>> = self
            .project
            .channels
            .iter()
            .map(|c| match &c.instrument {
                Instrument::Sampler(params) => params.path.clone(),
                Instrument::Synth(_) => None,
            })
            .collect();
        let samples = paths
            .iter()
            .map(|p| p.as_deref().and_then(|p| self.sample(p)))
            .collect();
        Snapshot::new(self.project.clone(), samples)
    }

    pub fn undo(&mut self) {
        if let Some(previous) = self.undo.pop() {
            self.redo
                .push(std::mem::replace(&mut self.project, previous.clone()));
            self.committed = previous;
        }
    }

    pub fn redo(&mut self) {
        if let Some(next) = self.redo.pop() {
            self.undo
                .push(std::mem::replace(&mut self.project, next.clone()));
            self.committed = next;
        }
    }

    /// Records an undo step once an edit has finished (no mouse button held),
    /// so a whole knob drag is one step.
    fn track_undo(&mut self, ctx: &egui::Context) {
        let editing = ctx.input(|i| i.pointer.any_down());
        if editing || self.project == self.committed {
            return;
        }
        self.undo
            .push(std::mem::replace(&mut self.committed, self.project.clone()));
        self.redo.clear();
        if self.undo.len() > UNDO_LIMIT {
            self.undo.remove(0);
        }
    }

    /// Keeps selections pointing at things that still exist.
    fn clamp_selection(&mut self) {
        self.view.selected = self
            .view
            .selected
            .min(self.project.channels.len().saturating_sub(1));
        self.view.pattern = self
            .view
            .pattern
            .min(self.project.patterns.len().saturating_sub(1));
        self.view.mixer_selected = self
            .view
            .mixer_selected
            .min(self.project.mixer.len().saturating_sub(1));
    }

    fn poll_engine(&mut self) {
        // Dropping here frees what the audio thread handed back.
        while self.garbage.pop().is_ok() {}
        for (track, peak) in self.peaks.iter_mut().enumerate() {
            *peak = self.shared.take_peak(track).max(*peak * 0.88);
        }
    }

    /// Sends the engine whatever changed this frame.
    fn sync_engine(&mut self) {
        self.shared
            .selected_channel
            .store(self.view.selected, Ordering::Relaxed);
        let transport = (self.view.song_mode, self.view.pattern);
        if self.sent_transport != Some(transport) {
            self.send(Command::SetSongMode(transport.0));
            self.send(Command::SetPattern(transport.1));
            self.sent_transport = Some(transport);
        }
        // Effect state for new mixer tracks is built here, off the audio thread.
        while self.fx_sent < self.project.mixer.len().min(MAX_MIXER_TRACKS) {
            let fx = Box::new(FxState::new(self.fx_rate));
            if self.commands.push(Command::AddFx(fx)).is_err() {
                return;
            }
            self.fx_sent += 1;
        }
        if self.sent_project.as_ref() != Some(&self.project) {
            let snapshot = Box::new(self.snapshot());
            if self.commands.push(Command::SetSnapshot(snapshot)).is_ok() {
                self.sent_project = Some(self.project.clone());
            }
        }
    }

    fn take_screenshot(&mut self, ctx: &egui::Context) {
        let Some(shot) = &mut self.screenshot else {
            return;
        };
        shot.frames += 1;
        if shot.frames == SCREENSHOT_AFTER_FRAMES {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
        }
        let image = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(image) = image {
            let [width, height] = image.size;
            let saved = image::save_buffer(
                &shot.path,
                image.as_raw(),
                width as u32,
                height as u32,
                image::ColorType::Rgba8,
            );
            if let Err(e) = saved {
                eprintln!("could not save the screenshot: {e}");
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

impl eframe::App for FaderApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.clamp_selection();
        self.poll_engine();
        input::handle_midi(self);
        input::handle_keyboard(self, ctx);
        toolbar::show(self, ctx);
        browser::show(self, ctx);
        playlist::show(self, ctx);
        rack::show(self, ctx);
        piano_roll::show(self, ctx);
        mixer::show(self, ctx);
        panels::channel_settings(self, ctx);
        panels::midi_settings(self, ctx);
        self.clamp_selection();
        self.sync_engine();
        self.track_undo(ctx);
        self.take_screenshot(ctx);
        // Keep meters, the playhead and MIDI controls live.
        ctx.request_repaint_after(Duration::from_millis(16));
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Err(e) = self.config.save() {
            eprintln!("{e}");
        }
    }
}

fn read_project(path: &Path) -> Result<Project, String> {
    let size = std::fs::metadata(path)
        .map_err(|e| format!("could not open {}: {e}", path.display()))?
        .len();
    if size > MAX_PROJECT_BYTES {
        return Err(format!(
            "{} is too large to be a Fader project",
            path.display()
        ));
    }
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("could not read {}: {e}", path.display()))?;
    Project::from_json(&text)
}

/// The project a new session starts with: a drum kit from the sample library,
/// a synth, and a simple beat so pressing play makes sound straight away.
pub fn starter_project(library: &[PathBuf]) -> Project {
    const DRUMS: [(&str, &str, &[u32]); 4] = [
        ("Kick", "808 Kick.wav", &[0, 4, 8, 12]),
        ("Snare", "808 Snare.wav", &[4, 12]),
        ("Hat", "808 CH.wav", &[2, 6, 10, 14]),
        ("Open hat", "808 OH.wav", &[]),
    ];
    const BASS: [(u32, u8); 4] = [(0, 36), (3, 36), (6, 39), (10, 34)];

    let mut project = Project::new();
    for (name, file, steps) in DRUMS {
        let mut channel = Channel::sampler(name, library::find_by_name(library, file));
        channel.mixer_track = 1;
        let index = project.add_channel(channel);
        for &step in steps {
            project.toggle_step(0, index, step);
        }
    }
    let mut synth = Channel::synth("Synth");
    synth.mixer_track = 2;
    let synth = project.add_channel(synth);
    for (step, pitch) in BASS {
        let note = Note {
            start: step * TICKS_PER_STEP,
            len: 2 * TICKS_PER_STEP,
            pitch,
            vel: 100,
        };
        project.patterns[0].notes_mut(synth).push(note);
    }
    project.mixer[1].name = "Drums".to_string();
    project.mixer[2].name = "Synth".to_string();
    project.clips = (0..4)
        .map(|bar| Clip {
            pattern: 0,
            track: 0,
            bar,
        })
        .collect();
    project
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starter_project_has_a_beat_even_without_a_library() {
        let project = starter_project(&[]);
        assert_eq!(project.channels.len(), 5);
        assert!(project.step_on(0, 0, 0));
        assert!(!project.patterns[0].notes(4).is_empty());
        assert_eq!(project.clips.len(), 4);
        let mut checked = project.clone();
        checked.sanitize();
        assert_eq!(checked, project);
    }

    /// Renders the starter beat with real samples from a library on disk:
    /// `FADER_LIBRARY=<folder> cargo test -p fader-app -- --ignored`
    #[test]
    #[ignore = "needs a sample library on disk"]
    fn starter_project_renders_audibly_with_a_real_library() {
        let root = PathBuf::from(
            std::env::var("FADER_LIBRARY").expect("set FADER_LIBRARY to a sample folder"),
        );
        let project = starter_project(&[root]);
        let samples: Vec<Option<Arc<Sample>>> = project
            .channels
            .iter()
            .map(|c| match &c.instrument {
                Instrument::Sampler(p) => {
                    p.path.as_ref().map(|p| Arc::new(Sample::load(p).unwrap()))
                }
                Instrument::Synth(_) => None,
            })
            .collect();
        assert!(
            samples.iter().filter(|s| s.is_some()).count() >= 4,
            "drum samples were not found"
        );
        let audio = render_offline(Snapshot::new(project, samples), 48_000, false, 0, 1.0);
        let peak = audio.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(peak > 0.2 && peak <= 1.0, "peak was {peak}");
        let out = std::env::temp_dir().join("fader-starter.wav");
        write_wav(&out, &audio, 48_000).unwrap();
        assert!(Sample::load(&out).unwrap().frames() > 48_000);
        let _ = std::fs::remove_file(out);
    }

    #[test]
    fn read_project_reports_a_missing_file() {
        assert!(read_project(Path::new("/no/such/song.fader")).is_err());
    }
}
