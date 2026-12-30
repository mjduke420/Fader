//! Application state and the per-frame loop. The UI thread owns the project;
//! whenever it changes, a snapshot is sent to the audio engine.

use crate::audio::{self, AudioOut};
use crate::browser::BrowserState;
use crate::config::Config;
use crate::dock::{self, Panel};
use crate::piano_roll::PianoState;
use crate::playlist::PlaylistState;
use crate::{input, live, mixer, panels, theme, toolbar, voice};
use eframe::egui;
use egui_dock::DockState;
use fader_control::server::{self as control_server, ControlServer};
use fader_control::{Response, Transport};
use fader_core::library;
use fader_core::{
    stretch_for, Channel, Instrument, Project, MAX_MIXER_TRACKS, MIXER_TRACKS, PLAYLIST_TRACKS,
    PPQ, TICKS_PER_STEP,
};
use fader_engine::{
    render_with_plugins, write_flac, write_wav, Command, FxState, Garbage, Sample, Shared, Snapshot,
};
use fader_midi::{
    layout_message, layout_report, light_message, live_pad_lights, pad_action, pad_hit, pad_lights,
    shift_message, DawLink, MidiHub, PadAction, PadMode, PadState, PadView, Target, PAD_COUNT,
};
use rtrb::{Consumer, Producer};
use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const UNDO_LIMIT: usize = 100;
const PROJECT_EXTENSION: &str = "fader";
/// Largest project file that will be opened.
const MAX_PROJECT_BYTES: u64 = 50 * 1024 * 1024;
/// How readily a rise in level counts as a hit when slicing a break.
const BREAK_SENSITIVITY: f32 = 0.6;
const EXPORT_RATE: u32 = 44_100;
const EXPORT_TAIL_SECONDS: f32 = 2.0;
/// Longer songs are refused: the render runs on the UI thread, in memory.
const EXPORT_MAX_SECONDS: f64 = 30.0 * 60.0;
/// Frames to wait before taking a `--screenshot`, so the layout has settled.
const SCREENSHOT_AFTER_FRAMES: u32 = 30;
/// Recent MIDI messages kept for the MIDI window.
const MONITOR_LINES: usize = 10;
/// How long a rack channel stays lit after it is played.
pub const FLASH_TIME: Duration = Duration::from_millis(180);

/// What the MIDI thread tells the interface.
pub enum MidiEvent {
    /// Every message as it arrived, for the monitor and the log.
    Seen { daw: bool, message: [u8; 3] },
    /// A message to act on: a key, a knob, a button, or a note a pad plays.
    Message { daw: bool, message: [u8; 3] },
    /// The pads changed mode; `on_controller` says the controller did it itself.
    PadMode { mode: PadMode, on_controller: bool },
    /// A pad went down or came up.
    Pad { pad: usize, pressed: bool },
    /// A pad asked to toggle a step of the selected channel.
    Step(usize),
    /// Live mode: a pad was pressed, with or without Shift held; the left
    /// half is deck A, the right half deck B.
    LivePad { pad: usize, shift: bool },
}

/// What the interface is showing; not part of the saved project.
pub struct View {
    pub selected: usize,
    pub pattern: usize,
    pub song_mode: bool,
    /// Live mode: each channel loops a pattern of its own. Comes before
    /// `song_mode` when both are set.
    pub live: bool,
    pub recording: bool,
    pub show_browser: bool,
    pub show_playlist: bool,
    pub show_rack: bool,
    pub show_piano: bool,
    pub show_mixer: bool,
    pub show_channel: bool,
    pub show_flkey: bool,
    pub show_midi: bool,
    pub mixer_selected: usize,
    /// A mixer channel waiting for a click on the channel to play into.
    pub side_chain_from: Option<usize>,
    /// Live mode: the pattern highlighted in the pattern list.
    pub live_browse: usize,
    /// The highlight moved, so the pattern list scrolls to show it.
    pub live_browse_moved: bool,
    /// Live mode: loading patterns onto pads (the Record button), so up and
    /// down move through the pattern list and a pad takes the highlighted
    /// pattern.
    pub browsing: bool,
    /// Effect windows that are open: which mixer track, which effect.
    pub fx_windows: Vec<(usize, crate::mixer_fx::FxKind)>,
    pub status: String,
}

impl View {
    /// Pattern mode: the current pattern loops, with every channel in it.
    pub fn pattern_mode(&self) -> bool {
        !self.song_mode && !self.live
    }

    /// Whether a docked panel is open.
    pub fn shown(&self, panel: Panel) -> bool {
        match panel {
            Panel::Browser => self.show_browser,
            Panel::Playlist => self.show_playlist,
            Panel::Rack => self.show_rack,
            Panel::PianoRoll => self.show_piano,
            Panel::Mixer => self.show_mixer,
            Panel::Channel => self.show_channel,
            Panel::Flkey => self.show_flkey,
        }
    }

    pub fn shown_mut(&mut self, panel: Panel) -> &mut bool {
        match panel {
            Panel::Browser => &mut self.show_browser,
            Panel::Playlist => &mut self.show_playlist,
            Panel::Rack => &mut self.show_rack,
            Panel::PianoRoll => &mut self.show_piano,
            Panel::Mixer => &mut self.show_mixer,
            Panel::Channel => &mut self.show_channel,
            Panel::Flkey => &mut self.show_flkey,
        }
    }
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
    /// Where the main window's panels are docked.
    pub dock: DockState<Panel>,
    pub piano: PianoState,
    pub playlist: PlaylistState,
    pub peaks: Vec<f32>,
    /// Rendered pattern waveforms for live mode's decks.
    waveforms: crate::waveform::Waveforms,
    /// Counts the project versions sent to the engine, so waveforms know
    /// when to render again.
    project_generation: u64,
    /// Copies of recordings stretched to the tempo.
    stretcher: crate::stretcher::Stretcher,
    /// Waveforms of the recordings on the playlist.
    pub outlines: crate::audio_clips::Outlines,
    /// Live mode: each deck's level, falling back slowly like the meters.
    pub deck_peaks: [f32; fader_core::live_set::DECK_COUNT],
    pub held: HashMap<u8, HeldNote>,
    pub midi_rx: Receiver<MidiEvent>,
    pub pads: Arc<PadState>,
    /// The FLkey's DAW port, when DAW mode is on. Dropping it turns it off.
    pub daw_link: Option<DawLink>,
    /// The latest MIDI messages, newest last.
    pub monitor: VecDeque<String>,
    /// Which pads are held down, for their lights.
    pub pad_held: [bool; PAD_COUNT],
    /// When each rack channel was last played by hand.
    pub played: HashMap<usize, Instant>,
    /// The pad lights as last sent to the controller.
    lights_sent: Option<[u8; PAD_COUNT]>,
    /// The pad mode last announced, so a repeat does not reopen windows.
    pad_mode_shown: Option<PadMode>,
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
    sent_transport: Option<(bool, bool, usize)>,
    /// Live mode's launch grid and deck gains as last sent to the engine.
    pub live_sent: Option<crate::live_control::Sent>,
    committed: Project,
    undo: Vec<Project>,
    redo: Vec<Project>,
    screenshot: Option<Screenshot>,
    /// The port an AI assistant (through `fader-mcp`) uses to drive the app.
    control: Option<ControlServer>,
    /// A microphone take in progress.
    recorder: Option<crate::recorder::Recorder>,
    /// The sample editor window, when open.
    editor: Option<crate::sample_editor::SampleEditor>,
    /// The microphone being sung into, while the voice strip is open.
    pub voice: Option<voice::Microphone>,
    /// The amp being played, while the guitar strip is open. Never together
    /// with the voice.
    pub guitar: Option<voice::Microphone>,
    /// When the amp's sound was last looked for, after it was switched off.
    amp_looked_for: std::time::Instant,
    /// The amp's own panel, while it is shown.
    pub amp_panel: Option<crate::katana_panel::AmpPanel>,
    /// The microphone test window, when open.
    pub mic_test: Option<crate::mic_test::MicTest>,
    /// Seconds of sound queued ahead of the speakers.
    output_delay: f32,
    /// Installed plugins, and those playing channels.
    pub plugins: crate::plugin_rack::PluginRack,
}

mod audio_tools;
mod midi;
mod singing;
mod starter;
mod templates;

pub use audio_tools::{edit_audio_menu, is_removable_recording};
pub use starter::starter_project;
pub use templates::{Template, TEMPLATES};

impl FaderApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        screenshot: Option<PathBuf>,
        midi_log: Option<PathBuf>,
    ) -> Self {
        theme::apply(&cc.egui_ctx);
        // Our own drum kit and instruments, written on first run so a new
        // install makes sound without any sample packs.
        let kit = crate::config::install_kit();
        let config = Config::load();
        // Not for screenshot runs, which would take over a running app's port.
        let control = if screenshot.is_none() {
            let ctx = cc.egui_ctx.clone();
            let file = control_server::info_path();
            Some(control_server::start(file.as_deref(), move || {
                ctx.request_repaint()
            }))
        } else {
            None
        };
        let control_error = match &control {
            Some(Err(e)) => Some(format!("AI control is off: {e}")),
            _ => None,
        };
        let control = control.and_then(Result::ok);
        let shared = Arc::new(Shared::new());
        let (audio, handle) = audio::start(shared.clone());
        let (audio, audio_status) = match audio {
            Ok(out) => {
                let status = format!("{} · {} Hz", out.device, out.rate);
                (Some(out), status)
            }
            Err(e) => (None, format!("No audio: {e}")),
        };
        let output_delay = audio.as_ref().map_or(0.0, |out| out.delay);
        let (midi_tx, midi_rx) = channel();
        let (midi_log, log_error) = match midi_log.map(std::fs::File::create) {
            Some(Ok(file)) => (Some(file), None),
            Some(Err(e)) => (None, Some(format!("could not write the MIDI log: {e}"))),
            None => (None, None),
        };
        let project = starter_project(&config.library_dirs);
        let status = if let Err(e) = &kit {
            format!("Could not write Fader's own sounds: {e}")
        } else if let Some(e) = control_error {
            e
        } else if config.library_dirs.is_empty() {
            "No sample library found. Use File > Add sample folder.".to_string()
        } else {
            "Ready. Space plays; the computer keyboard and MIDI keys play the selected channel."
                .to_string()
        };
        let mut app = Self {
            control,
            recorder: None,
            editor: None,
            voice: None,
            guitar: None,
            amp_looked_for: std::time::Instant::now(),
            amp_panel: None,
            mic_test: None,
            output_delay,
            plugins: Default::default(),
            committed: project.clone(),
            project,
            view: View {
                selected: 0,
                pattern: 0,
                song_mode: false,
                live: false,
                recording: false,
                show_browser: true,
                show_playlist: true,
                show_rack: true,
                show_piano: true,
                show_mixer: true,
                show_channel: true,
                show_flkey: true,
                show_midi: false,
                mixer_selected: 0,
                side_chain_from: None,
                live_browse: 0,
                live_browse_moved: false,
                browsing: false,
                fx_windows: Vec::new(),
                status,
            },
            config,
            shared,
            audio_status,
            midi: MidiHub::empty(),
            learn: None,
            path: None,
            browser: BrowserState::default(),
            dock: dock::default_layout(),
            piano: PianoState::default(),
            playlist: PlaylistState::default(),
            peaks: vec![0.0; MAX_MIXER_TRACKS],
            deck_peaks: [0.0; fader_core::live_set::DECK_COUNT],
            waveforms: crate::waveform::Waveforms::default(),
            project_generation: 0,
            stretcher: crate::stretcher::Stretcher::default(),
            outlines: crate::audio_clips::Outlines::default(),
            held: HashMap::new(),
            midi_rx,
            pads: Arc::new(PadState::default()),
            daw_link: None,
            monitor: VecDeque::new(),
            pad_held: [false; PAD_COUNT],
            played: HashMap::new(),
            lights_sent: None,
            pad_mode_shown: None,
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
            live_sent: None,
            undo: Vec::new(),
            redo: Vec::new(),
            screenshot: screenshot.map(|path| Screenshot { path, frames: 0 }),
        };
        app.restore_layout();
        app.connect_midi();
        app.plugins.look();
        if let Some(error) = log_error {
            app.view.status = error;
        }
        app
    }

    /// Puts a curve for a knob or switch on the playlist.
    pub fn automate(&mut self, target: fader_core::AutoTarget) {
        self.view.status = match self.project.automate(target) {
            Some(_) => format!(
                "\"{}\" is on the playlist. Shape its curve there; it plays in song mode.",
                self.project.auto_label(target)
            ),
            None => "Could not add automation: the playlist has too many curves.".to_string(),
        };
    }

    /// Turns recording on or off. Turning it on starts the pattern playing,
    /// so pads and keys land on the nearest step, in time.
    pub fn toggle_record(&mut self) {
        self.view.recording = !self.view.recording;
        if self.view.recording {
            self.view.song_mode = false;
            self.view.live = false;
            if !self.is_playing() {
                self.toggle_play();
            }
            self.view.status =
                "Recording: pads and keys land on the nearest step of this pattern.".to_string();
        }
    }

    /// A pattern's waveform as it sounds now, or `None` while it renders.
    pub fn waveform(&mut self, pattern: usize) -> Option<std::sync::Arc<Vec<f32>>> {
        if pattern >= self.project.patterns.len() {
            return None;
        }
        let mut waves = std::mem::take(&mut self.waveforms);
        let found = waves.get(self.project_generation, pattern, || self.picture());
        self.waveforms = waves;
        found
    }

    pub fn send(&mut self, command: Command) {
        self.try_send(command);
    }

    /// Hands a command to the audio engine. Returns false when the engine
    /// is not keeping up and the command was dropped.
    pub fn try_send(&mut self, command: Command) -> bool {
        let sent = self.commands.push(command).is_ok();
        if !sent {
            self.view.status = "The audio engine is not responding.".to_string();
        }
        sent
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
        self.view.selected = self.project.add_channel(sampler_for(stem(path), path));
    }

    /// Puts a recording on the playlist: at a track and tick, or on the first
    /// track with room at the start of the song.
    pub fn place_audio_clip(&mut self, path: &Path, at: Option<(usize, u32)>) {
        let Some(sample) = self.sample(path) else {
            return;
        };
        let name = stem(path);
        let seconds = sample.seconds();
        let (track, start) = at.unwrap_or_else(|| {
            let bars = seconds * f64::from(self.project.bpm) / 240.0;
            let bars = (bars.ceil() as u32).max(1);
            let free = (0..PLAYLIST_TRACKS).find(|&t| self.project.track_free(t, 0, bars));
            (free.unwrap_or(PLAYLIST_TRACKS - 1), 0)
        });
        let placed = self
            .project
            .add_audio_clip(&name, path.to_path_buf(), seconds, track, start);
        // Fader's own risers fill whole bars at any tempo.
        if let (Some(index), Some(made_at)) = (placed, fader_engine::kit::effect_bpm(path)) {
            let bpm = self.project.bpm;
            let clip = &mut self.project.audio[index];
            clip.follow_bpm = made_at;
            clip.trim_end(u32::MAX, bpm, seconds);
        }
        self.view.show_playlist = true;
        self.view.status = match placed {
            Some(_) => format!(
                "{name} is on the playlist and plays in SONG mode. Right-click it to make it follow the tempo, split it or slice it."
            ),
            None => "The playlist has no room for more recordings.".into(),
        };
    }

    /// Cuts a drum break where its hits start: a channel with a slice on
    /// each key, and a new pattern that plays them.
    pub fn slice_break(&mut self, path: &Path) {
        let Some(sample) = self.sample(path) else {
            return;
        };
        let total = sample.frames();
        let hits =
            fader_engine::chop::onsets(&sample.data, sample.rate, 0..total, BREAK_SENSITIVITY);
        self.add_break(path, &hits, total, sample.seconds());
    }

    /// The same with the cuts already made, at these frames of `total`.
    pub(crate) fn add_break(&mut self, path: &Path, cuts: &[usize], total: usize, seconds: f64) {
        let mut starts = vec![0.0];
        // One right at the top is the first slice's own start.
        let soon = (0.01 / seconds.max(0.01)) as f32;
        let fractions = cuts.iter().map(|&cut| cut as f32 / total.max(1) as f32);
        starts.extend(fractions.filter(|&f| f > soon));
        let name = stem(path);
        let added = self
            .project
            .add_break(&name, path.to_path_buf(), seconds, &starts);
        let Some((pattern, channel)) = added else {
            self.view.status = "No room for another channel or pattern.".into();
            return;
        };
        self.view.pattern = pattern;
        self.view.selected = channel;
        self.view.show_rack = true;
        self.view.show_piano = true;
        let count = starts.len().min(fader_core::audio_clip::MAX_SLICES);
        self.view.status = format!(
            "{name}: {count} slices on the keys from C5 up, in a new pattern. Move the notes in the piano roll to rearrange it."
        );
    }

    /// Asks for a sample file, starting in the sample library, and adds it
    /// as a new channel.
    pub fn add_channel_from_file(&mut self) {
        let mut dialog = rfd::FileDialog::new()
            .set_title("Add a sample")
            .add_filter("Audio", &library::AUDIO_EXTENSIONS);
        if let Some(dir) = self.config.library_dirs.first() {
            dialog = dialog.set_directory(dir);
        }
        if let Some(path) = dialog.pick_file() {
            self.add_sampler_channel(&path);
        }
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

    /// Puts the panels back where they were docked last time. A layout that
    /// cannot be read, or has lost a panel, is replaced by the default.
    fn restore_layout(&mut self) {
        let saved = self
            .config
            .dock
            .clone()
            .and_then(|layout| dock::from_text(&layout));
        if let Some(layout) = saved {
            for panel in Panel::ALL {
                *self.view.shown_mut(panel) = dock::contains(&layout, panel);
            }
            self.dock = layout;
        }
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

    /// A new song in a genre, ready to play from the playlist.
    pub fn new_from_template(&mut self, template: &Template) {
        let project = template.project(&self.config.library_dirs);
        self.replace_project(project, None);
        self.view.song_mode = true;
        self.view.live = false;
        self.view.show_playlist = true;
        self.view.status = format!("New {} song. Press Play to hear it.", template.name);
    }

    /// Adds a genre's drums to the channel rack.
    pub fn add_drum_kit(&mut self, template: &Template) {
        let first = self.project.channels.len();
        let added = template.add_kit(&mut self.project, &self.config.library_dirs);
        self.view.status = if added {
            self.view.selected = first;
            self.view.show_rack = true;
            format!("Added the {} drums to the channel rack.", template.name)
        } else {
            "The channel rack has no room for a drum kit.".to_string()
        };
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
        if let Some(path) = dialog.pick_file() {
            self.open_path(path);
        }
    }

    /// Opens a project file, as File > Open does or `--open` asks.
    pub fn open_path(&mut self, path: PathBuf) {
        match read_project(&path) {
            Ok(project) => {
                let name = path.file_name().unwrap_or(path.as_os_str());
                self.view.status = format!("Opened {}", name.to_string_lossy());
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
        self.plugins.settle(&mut self.project);
        let result = self.project.to_json().and_then(|json| {
            std::fs::write(path, json)
                .map_err(|e| format!("could not save {}: {e}", path.display()))
        });
        self.view.status = match result {
            Ok(()) => format!("Saved {}", path.display()),
            Err(e) => e,
        };
    }

    /// Renders the current pattern, or the whole song in song mode, to a WAV
    /// or FLAC file; the file name's extension picks the format.
    pub fn export_audio(&mut self) {
        let dialog = rfd::FileDialog::new()
            .add_filter("WAV audio", &["wav"])
            .add_filter("FLAC audio", &["flac"])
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
        self.plugins.settle(&mut self.project);
        // Copies of the plugins, so the ones being played are left alone.
        let (offline, slots) = self.plugins.offline(&mut self.project, EXPORT_RATE);
        let snapshot = self.snapshot(true);
        let (audio, slots) = render_with_plugins(
            snapshot,
            EXPORT_RATE,
            self.view.song_mode,
            self.view.pattern,
            EXPORT_TAIL_SECONDS,
            slots,
        );
        let missing = offline.missing.join("; ");
        offline.stop(slots);
        let flac = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("flac"));
        let written = if flac {
            write_flac(&path, &audio, EXPORT_RATE)
        } else {
            write_wav(&path, &audio, EXPORT_RATE)
        };
        self.view.status = match written {
            Ok(()) if missing.is_empty() => format!("Exported {}", path.display()),
            Ok(()) => format!("Exported {}, but {missing}", path.display()),
            Err(e) => e,
        };
    }

    /// The project and its samples for the engine. With `now`, recordings
    /// that follow the tempo are stretched before this returns; otherwise the
    /// best there is goes out, and again when the rest is ready.
    fn snapshot(&mut self, now: bool) -> Snapshot {
        let bpm = self.project.bpm;
        let channels: Vec<Option<(PathBuf, f64)>> = self
            .project
            .channels
            .iter()
            .map(|c| match &c.instrument {
                Instrument::Sampler(p) => {
                    let ratio = if p.follow_bpm > 0.0 {
                        stretch_for(p.follow_bpm, p.tune, bpm)
                    } else {
                        1.0
                    };
                    Some((p.path.clone()?, ratio))
                }
                Instrument::Synth(_) | Instrument::Bass(_) | Instrument::Plugin(_) => None,
            })
            .collect();
        let clips: Vec<Option<(PathBuf, f64)>> = self
            .project
            .audio
            .iter()
            .map(|c| Some((c.path.clone(), stretch_for(c.follow_bpm, c.tune, bpm))))
            .collect();
        let [samples, audio] = [channels, clips].map(|wanted| {
            wanted
                .into_iter()
                .map(|wanted| {
                    let (path, ratio) = wanted?;
                    let source = self.sample(&path)?;
                    Some(self.stretcher.get(&path, &source, ratio, now))
                })
                .collect()
        });
        self.stretcher.forget_unused();
        Snapshot::new(self.project.clone(), samples).with_audio(audio)
    }

    /// The project for drawing a waveform on another thread, where plugins
    /// cannot go: Fader's own synth stands in for them.
    fn picture(&mut self) -> Snapshot {
        let snapshot = self.snapshot(false);
        let mut project = snapshot.project().clone();
        for channel in &mut project.channels {
            if matches!(channel.instrument, Instrument::Plugin(_)) {
                channel.instrument = fader_core::Channel::synth("").instrument;
            }
        }
        snapshot.with_project(project)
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

    /// Carries out requests from an AI assistant. Edits replace the project
    /// like any other change, so they show at once and Ctrl+Z undoes them.
    fn serve_control(&mut self) {
        let Some(server) = &self.control else {
            return;
        };
        let jobs: Vec<_> = server.jobs.try_iter().collect();
        for job in jobs {
            // Its caller was already told it failed and may be retrying.
            if job.is_stale() {
                continue;
            }
            match fader_control::apply(&self.project, &job.op, &self.config.library_dirs) {
                Ok(outcome) => {
                    if let Some(project) = outcome.project {
                        self.project = project;
                        self.view.status = "Changed by the AI assistant (Ctrl+Z undoes it).".into();
                    }
                    match outcome.transport {
                        Some(Transport::Play { song }) => {
                            self.view.song_mode = song;
                            self.view.live = false;
                            self.play();
                        }
                        Some(Transport::Stop) => self.stop(),
                        None => {}
                    }
                    job.answer(Response::success(outcome.result));
                }
                Err(e) => job.answer(Response::failure(e)),
            }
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
        while let Ok(item) = self.garbage.pop() {
            match item {
                Garbage::Take(take) => self.finish_take_from_engine(&take),
                Garbage::Plugin(slot) => self.plugins.returned(*slot, &mut self.commands),
                _ => {}
            }
        }
        for (track, peak) in self.peaks.iter_mut().enumerate() {
            *peak = self.shared.take_peak(track).max(*peak * 0.88);
        }
        for (deck, peak) in self.deck_peaks.iter_mut().enumerate() {
            *peak = self.shared.take_deck_peak(deck).max(*peak * 0.88);
        }
    }

    /// Keeps the running plugins and the project in step.
    fn sync_plugins(&mut self, ctx: &egui::Context) {
        let editing = ctx.input(|i| i.pointer.any_down());
        let rate = self.fx_rate as u32;
        let news = self
            .plugins
            .sync(&mut self.project, &mut self.commands, rate, editing);
        if let Some(news) = news {
            self.view.status = news;
        }
    }

    /// Sends the engine whatever changed this frame.
    fn sync_engine(&mut self) {
        self.shared
            .selected_channel
            .store(self.view.selected, Ordering::Relaxed);
        let transport = (self.view.song_mode, self.view.live, self.view.pattern);
        if self.sent_transport != Some(transport) {
            self.send(Command::SetSongMode(transport.0));
            self.send(Command::SetLive(transport.1));
            self.send(Command::SetPattern(transport.2));
            self.sent_transport = Some(transport);
        }
        crate::live_control::sync(self);
        // Effect state for new mixer tracks is built here, off the audio thread.
        while self.fx_sent < self.project.mixer.len().min(MAX_MIXER_TRACKS) {
            let fx = Box::new(FxState::new(self.fx_rate));
            if self.commands.push(Command::AddFx(fx)).is_err() {
                return;
            }
            self.fx_sent += 1;
        }
        if self.stretcher.arrived() {
            self.sent_project = None;
        }
        if self.sent_project.as_ref() != Some(&self.project) {
            let snapshot = Box::new(self.snapshot(false));
            if self.commands.push(Command::SetSnapshot(snapshot)).is_ok() {
                self.sent_project = Some(self.project.clone());
                self.project_generation += 1;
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
        self.serve_control();
        self.poll_recorder();
        input::handle_midi(self);
        input::handle_keyboard(self, ctx);
        toolbar::show(self, ctx);
        voice::show(self, ctx);
        self.find_lost_amp();
        crate::guitar::show(self, ctx);
        crate::katana_panel::show(self, ctx);
        if self.view.live {
            live::show(self, ctx);
        } else {
            dock::show(self, ctx);
            mixer::windows(self, ctx);
        }
        panels::midi_settings(self, ctx);
        self.show_editor(ctx);
        crate::mic_test::show(self, ctx);
        self.clamp_selection();
        self.sync_plugins(ctx);
        self.sync_engine();
        self.update_pad_lights();
        self.track_undo(ctx);
        self.take_screenshot(ctx);
        // Keep meters, the playhead and MIDI controls live.
        ctx.request_repaint_after(Duration::from_millis(16));
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Lets go of the amp properly.
        self.amp_panel = None;
        self.plugins.close(&mut self.commands, &mut self.garbage);
        match dock::to_text(&self.dock) {
            Ok(layout) => self.config.dock = Some(layout),
            Err(e) => eprintln!("could not save the panel layout: {e}"),
        }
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

/// What a sample is called: its file's name, without the ending.
fn stem(path: &Path) -> String {
    path.file_stem()
        .map_or_else(|| "Sampler".into(), |s| s.to_string_lossy().into_owned())
}

/// A sampler channel for a file. Fader's own pitched instruments play at
/// their recorded root note and stop when the key is let go; everything
/// else plays as a one-shot.
pub fn sampler_for(name: impl Into<String>, path: &Path) -> Channel {
    fader_control::sampler_channel(&name.into(), path)
}

#[cfg(test)]
mod tests;
