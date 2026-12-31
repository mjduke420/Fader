//! The Record workspace: the voice or the guitar, whichever is on, with
//! everything about a take beside the Record button, the take itself drawn
//! over what is playing, and the amp's or the voice's own controls below.

use crate::app::FaderApp;
use crate::voice::{self, input_level, mixer_picker, output_knobs, record_button, timing};
use crate::{gauges, katana_panel, mic_test, theme, widgets};
use eframe::egui::{self, pos2, vec2, Align2, Button, Color32, Rect, RichText, Sense};
use fader_core::guitar::GuitarSettings;
use fader_core::singing::VoiceSettings;
use fader_core::TICKS_PER_BAR;
use fader_engine::{Command, TakeProgress};
use std::sync::atomic::Ordering;

const SIDE_WIDTH: f32 = 272.0;
const LABEL_WIDTH: f32 = 84.0;
const RULER_HEIGHT: f32 = 24.0;
/// How much of the height goes to what is playing, over the take.
const BACKING_SHARE: f32 = 0.24;
/// How finely the take is drawn while it is recorded.
const COLUMNS: usize = 720;

/// The take being recorded or the last one, as far as it can be seen.
#[derive(Default)]
pub struct TakeView {
    /// The loudest in each column so far.
    peaks: Vec<f32>,
    /// How far it got, 0 to 1.
    share: f32,
    bars: u32,
    /// The song's place where it started.
    start: u32,
    running: bool,
    /// What it became, once it is a pattern.
    pub made: Option<Made>,
}

pub struct Made {
    pub name: String,
    pub pattern: usize,
    pub channel: usize,
}

impl TakeView {
    /// Takes in how far the recording is and how loud it was just now.
    fn follow(&mut self, progress: TakeProgress, peak: f32, bars: u32, tick: u32) {
        let TakeProgress::Recording(share) = progress else {
            if matches!(progress, TakeProgress::Waiting(_)) {
                *self = Self::default();
            }
            self.running = false;
            return;
        };
        let share = share.clamp(0.0, 1.0);
        if !self.running {
            let done = (share * (bars * TICKS_PER_BAR) as f32) as u32;
            *self = Self {
                peaks: vec![0.0; COLUMNS],
                bars,
                start: tick.saturating_sub(done),
                running: true,
                ..Self::default()
            };
        }
        // Everything since the last frame, so that no column stays empty.
        let column = |share: f32| ((share * COLUMNS as f32) as usize).min(COLUMNS - 1);
        for peak_there in &mut self.peaks[column(self.share)..=column(share)] {
            *peak_there = peak_there.max(peak);
        }
        self.share = share;
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// Listens to the input that is on, in every workspace.
pub fn listen(app: &mut FaderApp) {
    let bars = take_bars(app);
    let Some(input) = app.voice.as_mut().or(app.guitar.as_mut()) else {
        return;
    };
    let peak = app.shared.voice.take_peak();
    input.hear(peak);
    let progress = app.shared.voice.take.progress();
    let tick = app.shared.tick.load(Ordering::Relaxed);
    app.take.follow(progress, peak, bars, tick);
}

fn take_bars(app: &FaderApp) -> u32 {
    if app.guitar.is_some() {
        app.project.guitar.take_bars
    } else {
        app.project.voice.take_bars
    }
}

pub fn show(app: &mut FaderApp, ctx: &egui::Context) {
    let frame = egui::Frame::none().fill(theme::SURFACE).inner_margin(12.0);
    egui::SidePanel::left("record_side")
        .exact_width(SIDE_WIDTH)
        .resizable(false)
        .frame(frame)
        .show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| side(app, ui));
        });
    if app.guitar.is_some() && app.config.amp_panel {
        egui::TopBottomPanel::bottom("amp_panel")
            .frame(frame)
            .show(ctx, |ui| katana_panel::panel(app, ui));
    } else if app.voice.is_some() {
        egui::TopBottomPanel::bottom("voice_panel")
            .frame(frame)
            .show(ctx, |ui| voice::panel(app, ui));
    }
    let frame = egui::Frame::none().fill(theme::PANEL).inner_margin(12.0);
    egui::CentralPanel::default()
        .frame(frame)
        .show(ctx, |ui| take(app, ui));
}

/// A name on the left of its control.
fn row(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        let height = ui.spacing().interact_size.y;
        let (rect, _) = ui.allocate_exact_size(vec2(LABEL_WIDTH, height), Sense::hover());
        ui.painter().text(
            rect.left_center(),
            Align2::LEFT_CENTER,
            label,
            theme::font(theme::BODY),
            theme::TEXT_DIM,
        );
        add(ui);
    });
}

fn side(app: &mut FaderApp, ui: &mut egui::Ui) {
    source_switch(app, ui);
    ui.add_space(8.0);
    if app.guitar.is_some() {
        guitar_side(app, ui);
    } else if app.voice.is_some() {
        voice_side(app, ui);
    }
    ui.add_space(10.0);
    ui.separator();
    free_take(app, ui);
}

/// Voice or guitar, one at a time. Clicking the one that is on turns it off.
fn source_switch(app: &mut FaderApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let half = vec2((ui.available_width() - 2.0) / 2.0, 34.0);
        let key = |ui: &mut egui::Ui, on: bool, label: &str| {
            let text = RichText::new(label).size(theme::LARGE);
            let button = if on {
                Button::new(text.color(theme::TEXT_ON)).fill(theme::ACCENT)
            } else {
                Button::new(text)
            };
            ui.add_sized(half, button)
        };
        if key(ui, app.voice.is_some(), "Voice")
            .on_hover_text(
                "Turns the microphone on or off. Wear headphones, or it will hear the speakers",
            )
            .clicked()
        {
            app.toggle_voice();
        }
        if key(ui, app.guitar.is_some(), "Guitar")
            .on_hover_text("Turns the sound from your amp, over USB, on or off")
            .clicked()
        {
            app.toggle_guitar();
        }
    });
}

fn guitar_side(app: &mut FaderApp, ui: &mut egui::Ui) {
    let Some(amp) = &app.guitar else {
        return;
    };
    let (level, silent, lost) = (amp.level(), amp.is_silent(), amp.is_lost());
    let device = amp.device.clone();
    row(ui, "Input", |ui| {
        let button = Button::new(&device).truncate();
        if ui
            .add(button)
            .on_hover_text("See the amp's level and pick which input to use")
            .clicked()
        {
            app.toggle_amp_test();
        }
    });
    row(ui, "Level", |ui| {
        input_level(ui, level, app.project.guitar.gate)
    });
    // Not a fault: an amp's own noise gate sends exact silence at rest.
    if lost {
        ui.label("The amp is off. Waiting for it.");
    } else if silent {
        ui.label(RichText::new("No signal while you are not playing").color(theme::TEXT_DIM))
            .on_hover_text(mic_test::AMP_SILENT_HELP);
    }
    let progress = app.shared.voice.take.progress();
    let idle = progress == TakeProgress::Idle;
    row(ui, "Length", |ui| {
        voice::take_bars(ui, idle, &mut app.project.guitar.take_bars)
    });
    if record_button(ui, progress, "Record guitar", "Play in")
        .on_hover_text("Records the amp in stereo, in time with the music, and makes it a new pattern. Press again to cancel.")
        .clicked()
    {
        app.toggle_take();
    }
    ui.add_space(6.0);
    row(ui, "Timing", |ui| {
        let tip = "If recorded guitar plays late, raise this; if it plays early, lower it. It applies to the next take.";
        if timing(ui, &mut app.config.guitar_timing, tip) {
            app.save_config();
        }
    });
    row(ui, "Plays through", |ui| {
        let tip = "The mixer track whose effects the guitar goes through, such as reverb";
        let project = &mut app.project;
        mixer_picker(ui, &project.mixer, &mut project.guitar.mixer_track, tip);
    });
    let hear = ui
        .checkbox(&mut app.config.guitar_monitor, "Hear it through Fader")
        .on_hover_text("Leave this off if you hear the amp itself, or you will hear the guitar twice. Tick it if the amp is turned down or you want Fader's effects.");
    if hear.changed() {
        app.send(Command::SetMonitor(app.config.guitar_monitor));
        app.save_config();
    }
    if ui
        .checkbox(&mut app.config.amp_panel, "Show the Katana panel")
        .on_hover_text("For a Boss Katana MkII: turn its knobs, change its presets and save them")
        .changed()
    {
        app.save_config();
    }
    ui.add_space(6.0);
    let default = GuitarSettings::default();
    let guitar = &mut app.project.guitar;
    output_knobs(
        ui,
        (&mut guitar.gate, default.gate),
        (&mut guitar.level, default.level),
        "How loud the guitar is, now and in the recorded pattern",
    );
}

fn voice_side(app: &mut FaderApp, ui: &mut egui::Ui) {
    let Some(microphone) = &app.voice else {
        return;
    };
    let (level, silent) = (microphone.level(), microphone.is_silent());
    let device = microphone.device.clone();
    row(ui, "Input", |ui| {
        let button = Button::new(&device).truncate();
        if ui
            .add(button)
            .on_hover_text("See the microphone's level and pick which one to use")
            .clicked()
        {
            app.toggle_mic_test();
        }
    });
    row(ui, "Level", |ui| {
        input_level(ui, level, app.project.voice.gate)
    });
    if silent {
        ui.label(RichText::new("No sound from the microphone").color(theme::RECORD))
            .on_hover_text(mic_test::SILENT_HELP);
    }
    let progress = app.shared.voice.take.progress();
    let idle = progress == TakeProgress::Idle;
    row(ui, "Length", |ui| {
        voice::take_bars(ui, idle, &mut app.project.voice.take_bars)
    });
    if record_button(ui, progress, "Record voice", "Sing in")
        .on_hover_text("Records your voice, as it sounds here, in time with the music, and makes it a new pattern. Press again to cancel.")
        .clicked()
    {
        app.toggle_take();
    }
    ui.add_space(6.0);
    row(ui, "Timing", |ui| {
        let tip = "If recorded vocals play late, raise this; if they play early, lower it. It applies to the next take.";
        if timing(ui, &mut app.config.voice_timing, tip) {
            app.save_config();
        }
    });
    row(ui, "Plays through", |ui| {
        let tip = "The mixer track whose effects your voice goes through, such as reverb";
        let project = &mut app.project;
        mixer_picker(ui, &project.mixer, &mut project.voice.mixer_track, tip);
    });
    let hear = ui
        .checkbox(&mut app.config.voice_monitor, "Hear myself")
        .on_hover_text("Untick to record without your own voice in the headphones");
    if hear.changed() {
        app.send(Command::SetMonitor(app.config.voice_monitor));
        app.save_config();
    }
    ui.add_space(6.0);
    let default = VoiceSettings::default();
    let voice = &mut app.project.voice;
    output_knobs(
        ui,
        (&mut voice.gate, default.gate),
        (&mut voice.level, default.level),
        "How loud your voice is, now and in the recorded pattern",
    );
}

/// Recording the microphone on its own, for the sample editor.
fn free_take(app: &mut FaderApp, ui: &mut egui::Ui) {
    let recording = app.is_recording_audio();
    ui.horizontal(|ui| {
        let button = if recording {
            Button::new("Stop").fill(theme::RECORD)
        } else {
            Button::new("Record a sample")
        };
        if ui
            .add(button)
            .on_hover_text("Records the microphone on its own, for as long as you like. Stopping saves it to Recordings and opens it in the sample editor to chop.")
            .clicked()
        {
            app.toggle_audio_recording();
        }
        if let Some((seconds, level)) = app.recording_progress() {
            ui.label(format!("{seconds:.1} s"));
            gauges::level_bar(ui, level, vec2(70.0, 6.0));
            return;
        }
        let testing = app.mic_test.as_ref().is_some_and(|test| !test.for_amp);
        if widgets::pick(ui, testing, "Test the mic")
            .on_hover_text("See the microphone's level and pick which one to use")
            .clicked()
        {
            app.toggle_mic_test();
        }
    });
}

/// What is happening, and the take over what is playing.
fn take(app: &mut FaderApp, ui: &mut egui::Ui) {
    if app.voice.is_none() && app.guitar.is_none() {
        ui.centered_and_justified(|ui| {
            let text = "Turn on Voice or Guitar to record in time with the music.";
            ui.label(
                RichText::new(text)
                    .size(theme::LARGE)
                    .color(theme::TEXT_DIM),
            );
        });
        return;
    }
    let progress = app.shared.voice.take.progress();
    heading(app, ui, progress);
    ui.add_space(6.0);
    let rect = ui.available_rect_before_wrap();
    ui.allocate_rect(rect, Sense::hover());
    timeline(app, ui, rect, progress);
}

fn heading(app: &mut FaderApp, ui: &mut egui::Ui, progress: TakeProgress) {
    let bars = if app.take.bars > 0 {
        app.take.bars
    } else {
        take_bars(app)
    };
    let (text, colour) = match (progress, &app.take.made) {
        (TakeProgress::Waiting(beats), _) => {
            (format!("Starts in {:.0}", beats.ceil()), theme::RECORD)
        }
        (TakeProgress::Recording(share), _) => {
            let bar = ((share * bars as f32) as u32 + 1).min(bars);
            (format!("Recording bar {bar} of {bars}"), theme::RECORD)
        }
        (TakeProgress::Idle, Some(made)) => (made.name.clone(), theme::TEXT),
        (TakeProgress::Idle, None) => ("Ready".to_string(), theme::TEXT_DIM),
    };
    ui.horizontal(|ui| {
        ui.set_height(30.0);
        ui.label(RichText::new(text).size(theme::TITLE).color(colour));
        let made = app.take.made.as_ref().map(|m| (m.pattern, m.channel));
        if let (TakeProgress::Idle, Some((pattern, channel))) = (progress, made) {
            ui.add_space(10.0);
            if ui
                .button("Trim or chop…")
                .on_hover_text("Opens the take in the sample editor")
                .clicked()
            {
                app.edit_pattern_audio(pattern, channel);
            }
            if ui
                .button("Show its pattern")
                .on_hover_text("Goes to Write with the new pattern")
                .clicked()
            {
                app.view.pattern = pattern;
                app.view.selected = channel;
                app.go(crate::workspace::Workspace::Write);
            }
        }
    });
}

fn timeline(app: &mut FaderApp, ui: &mut egui::Ui, rect: Rect, progress: TakeProgress) {
    let idle_view = app.take.bars == 0;
    let bars = if idle_view {
        take_bars(app)
    } else {
        app.take.bars
    };
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, theme::ROUNDING, theme::WELL);
    let ruler = rect.with_max_y(rect.top() + RULER_HEIGHT);
    painter.rect_filled(ruler, 0.0, theme::SURFACE);
    let below = rect.with_min_y(ruler.bottom());
    let backing = below.with_max_y(below.top() + below.height() * BACKING_SHARE);
    let lane = below.with_min_y(backing.bottom());

    let start = if idle_view {
        next_bar(app)
    } else {
        app.take.start
    };
    // In a pattern a take starts at the top; in a song its bars count on.
    let first = if app.view.song_mode && !app.view.live {
        start / TICKS_PER_BAR
    } else {
        0
    };
    let bar_width = rect.width() / bars as f32;
    for beat in 0..=bars * 4 {
        let x = rect.left() + beat as f32 * bar_width / 4.0;
        let bar_line = beat % 4 == 0;
        let (top, colour) = if bar_line {
            (rect.top(), theme::EDGE)
        } else {
            (backing.top(), theme::ROW_LIGHT)
        };
        painter.vline(x, top..=rect.bottom(), theme::stroke(1.0, colour));
        if bar_line && beat < bars * 4 {
            painter.text(
                pos2(x + 6.0, ruler.center().y),
                Align2::LEFT_CENTER,
                (first + beat / 4 + 1).to_string(),
                theme::font(theme::SMALL),
                theme::TEXT,
            );
        }
    }
    painter.hline(
        rect.x_range(),
        backing.bottom(),
        theme::stroke(1.0, theme::EDGE),
    );
    draw_backing(app, ui, backing, start, bars);
    if !app.take.peaks.is_empty() {
        let loudest = gauges::loudest(&app.take.peaks).max(0.1);
        let inner = lane.shrink2(vec2(0.0, lane.height() * 0.08));
        gauges::wave(&painter, inner, &app.take.peaks, loudest, |_| theme::SIGNAL);
        // The part still to come has nothing in it yet.
        let done = lane.left() + lane.width() * app.take.share;
        if app.take.running {
            painter.rect_filled(lane.with_min_x(done), 0.0, theme::WELL);
            painter.vline(done, rect.y_range(), theme::stroke(2.0, theme::PLAYHEAD));
        }
    }
    if progress != TakeProgress::Idle {
        painter.rect_stroke(lane.shrink(1.0), 0.0, theme::stroke(2.0, theme::RECORD));
    }
}

/// Where the next take would start in the song.
fn next_bar(app: &FaderApp) -> u32 {
    if !app.view.song_mode || app.view.live || !app.is_playing() {
        return 0;
    }
    (app.shared.tick.load(Ordering::Relaxed) / TICKS_PER_BAR + 1) * TICKS_PER_BAR
}

/// What is heard while recording, quietly: the pattern over and over, the
/// song's clips, or the patterns on the decks.
fn draw_backing(app: &mut FaderApp, ui: &egui::Ui, rect: Rect, start: u32, bars: u32) {
    let painter = ui.painter_at(rect);
    let bar_width = rect.width() / bars as f32;
    let label = |text: &str, at: egui::Pos2| {
        let font = theme::font(theme::SMALL);
        painter.text(at, Align2::LEFT_TOP, text, font, theme::TEXT);
    };
    let corner = rect.min + vec2(6.0, 4.0);
    if app.view.live {
        let playing: Vec<String> = ["A", "B"]
            .iter()
            .enumerate()
            .filter_map(|(deck, side)| {
                let pattern = crate::live_control::deck_state(app, deck).0?;
                let name = &app.project.patterns.get(pattern)?.name;
                Some(format!("Deck {side}: {name}"))
            })
            .collect();
        let text = if playing.is_empty() {
            "Both decks are stopped".to_string()
        } else {
            playing.join("    ")
        };
        label(&text, corner);
        return;
    }
    if !app.view.song_mode {
        let pattern = app.view.pattern;
        let Some((name, length)) = app
            .project
            .patterns
            .get(pattern)
            .map(|p| (p.name.clone(), p.bars.max(1)))
        else {
            return;
        };
        if let Some(peaks) = app.waveform(pattern) {
            let width = bar_width * length as f32;
            let loudest = gauges::loudest(&peaks);
            for round in 0..bars.div_ceil(length) {
                let left = rect.left() + round as f32 * width;
                let place = Rect::from_min_size(pos2(left, rect.top()), vec2(width, rect.height()));
                gauges::wave(&painter, place.shrink(4.0), &peaks, loudest, |_| {
                    theme::LED_OFF
                });
            }
        }
        label(&name, corner);
        return;
    }
    let end = start + bars * TICKS_PER_BAR;
    let row = 18.0;
    let mut rows: Vec<u32> = Vec::new();
    for clip in &app.project.clips {
        let from = clip.bar * TICKS_PER_BAR;
        let to = from + app.project.pattern_ticks(clip.pattern);
        if to <= start || from >= end {
            continue;
        }
        // Under one another where they play together.
        let line = rows
            .iter()
            .position(|&busy| busy <= from)
            .unwrap_or_else(|| {
                rows.push(0);
                rows.len() - 1
            });
        rows[line] = to;
        let x = |tick: u32| {
            let along = f64::from(tick) - f64::from(start);
            rect.left() + (along / f64::from(TICKS_PER_BAR)) as f32 * bar_width
        };
        let top = rect.top() + 3.0 + line as f32 * row;
        let block = Rect::from_min_max(pos2(x(from), top), pos2(x(to), top + row - 2.0));
        let colour = app
            .project
            .pattern_channel(clip.pattern)
            .map_or(theme::LED_OFF, |c| widgets::channel_colour(&app.project, c));
        let quiet: Color32 = gauges::blend(colour, theme::WELL, 0.35);
        painter.rect_filled(block.shrink2(vec2(1.0, 0.0)), theme::ROUNDING, quiet);
        if let Some(pattern) = app.project.patterns.get(clip.pattern) {
            let at = pos2(block.left().max(rect.left()) + 5.0, top + 1.0);
            label(&pattern.name, at);
        }
    }
    if rows.is_empty() {
        label("Nothing on the playlist here", corner);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_take_fills_in_as_it_is_recorded_with_no_gaps() {
        let mut view = TakeView::default();
        view.follow(TakeProgress::Waiting(2.0), 0.9, 4, 0);
        assert!(view.peaks.is_empty(), "the lead-in is not drawn");
        view.follow(TakeProgress::Recording(0.0), 0.2, 4, 5 * TICKS_PER_BAR);
        view.follow(TakeProgress::Recording(0.25), 0.5, 4, 6 * TICKS_PER_BAR);
        assert_eq!((view.bars, view.start), (4, 5 * TICKS_PER_BAR));
        assert!(view.peaks[..COLUMNS / 4].iter().all(|&p| p >= 0.2));
        assert!(view.peaks[COLUMNS / 4 + 1..].iter().all(|&p| p == 0.0));
        view.follow(TakeProgress::Recording(1.0), 0.1, 4, 0);
        view.follow(TakeProgress::Idle, 0.7, 4, 0);
        assert!(!view.running);
        assert_eq!(view.peaks.len(), COLUMNS, "it stays to be looked at");
        assert_eq!(view.peaks[COLUMNS - 1], 0.1);
        view.follow(TakeProgress::Waiting(4.0), 0.0, 2, 0);
        assert!(view.peaks.is_empty(), "the next one starts afresh");
    }
}
