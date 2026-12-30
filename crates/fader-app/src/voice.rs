//! The voice strip along the bottom, in every mode while the microphone is
//! on: the pitch corrector, the vocoder, where the voice goes, and
//! recording it as a new pattern.

use crate::app::FaderApp;
use crate::inputs::InputChoice;
use crate::mic_test::{self, SilenceWatch};
use crate::recorder::{open_exact, open_input, Input, InputStream};
use crate::{gauges, theme, widgets};
use eframe::egui::{self, vec2, Align2, Button, Color32, FontId, RichText, Sense};
use fader_core::singing::{
    Scale, VoiceSettings, KEY_NAMES, VOICE_GATE_MAX, VOICE_GATE_OFF, VOICE_MAX_LEVEL,
    VOICE_TAKE_BARS,
};
use fader_core::Wave;
use fader_engine::{Command, MicFeed, TakeProgress};
use std::ops::RangeInclusive;

/// Frames in the microphone's buffer; it hands over a quarter at a time.
const BUFFER_FRAMES: u32 = 512;
/// The quarter the audio library hands over when it picks the size, in seconds.
const DEFAULT_DELAY: f32 = 0.025;
/// How fast the level meter falls, per frame drawn.
const METER_FALL: f32 = 0.88;

pub const STRIP_HEIGHT: f32 = 106.0;
const KNOB_DIAMETER: f32 = 38.0;
const KNOB_WIDTH: f32 = 58.0;
const METER: egui::Vec2 = vec2(150.0, 8.0);
const RECORD_BUTTON: egui::Vec2 = vec2(150.0, 34.0);
const TUNE_COLOUR: Color32 = Color32::from_rgb(0x7d, 0xe0, 0x6a);
const VOCODER_COLOUR: Color32 = Color32::from_rgb(0xc0, 0x8c, 0xff);
/// How far the timing can be moved either way, in milliseconds.
const TIMING_RANGE: RangeInclusive<f32> = -150.0..=150.0;

/// The microphone, open. Dropping it closes it.
pub struct Microphone {
    _stream: InputStream,
    pub device: String,
    /// Seconds from the microphone to the engine's queue.
    pub delay: f32,
    level: f32,
    silence: SilenceWatch,
}

impl Microphone {
    /// Opens the chosen input (or the default one), and the feed that carries
    /// it to the engine.
    pub fn open(choice: Option<&InputChoice>) -> Result<(Microphone, MicFeed), String> {
        let (microphone, incoming, channels, rate) =
            Self::open_with(|buffer| open_input(choice, buffer))?;
        Ok((microphone, MicFeed::new(incoming, channels, rate)))
    }

    /// Opens an amp, in stereo. Never falls back to another input: that
    /// would record the room instead of the guitar.
    pub fn open_amp(choice: &InputChoice) -> Result<(Microphone, MicFeed), String> {
        let (amp, incoming, channels, rate) = Self::open_with(|buffer| open_exact(choice, buffer))?;
        let feed = MicFeed::new(incoming, channels, rate).in_stereo();
        Ok((amp, feed))
    }

    #[allow(clippy::type_complexity, reason = "split up again by both callers")]
    fn open_with(
        open: impl Fn(Option<u32>) -> Result<Input, String>,
    ) -> Result<(Microphone, rtrb::Consumer<f32>, usize, u32), String> {
        // Not every device takes a small buffer; any is better than none.
        let small = open(Some(BUFFER_FRAMES));
        let (input, delay) = match small {
            Ok(input) => {
                let delay = BUFFER_FRAMES as f32 / 4.0 / input.rate as f32;
                (input, delay)
            }
            Err(_) => (open(None)?, DEFAULT_DELAY),
        };
        let Input {
            stream,
            incoming,
            channels,
            rate,
            device,
            ..
        } = input;
        let microphone = Microphone {
            _stream: stream,
            device,
            delay,
            level: 0.0,
            silence: SilenceWatch::new(),
        };
        Ok((microphone, incoming, channels, rate))
    }

    /// Takes in the loudest it has been since the last frame.
    pub fn hear(&mut self, peak: f32) {
        self.silence.heard(peak);
        self.level = peak.max(self.level * METER_FALL);
    }

    /// True once its input has stopped: it was switched off or unplugged.
    pub fn is_lost(&self) -> bool {
        self._stream.is_lost()
    }

    pub fn level(&self) -> f32 {
        self.level
    }

    pub fn is_silent(&self) -> bool {
        self.silence.is_silent()
    }
}

pub fn show(app: &mut FaderApp, ctx: &egui::Context) {
    let Some(microphone) = &mut app.voice else {
        return;
    };
    microphone.hear(app.shared.voice.take_peak());
    egui::TopBottomPanel::bottom("voice")
        .exact_height(STRIP_HEIGHT)
        .show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal_top(|ui| {
                microphone_section(app, ui);
                ui.separator();
                tune_section(&mut app.project.voice, ui);
                ui.separator();
                vocoder_section(&mut app.project.voice, ui);
                ui.separator();
                key_section(&mut app.project, ui);
                ui.separator();
                output_section(app, ui);
                ui.separator();
                record_section(app, ui);
            });
        });
}

/// A column of the strip, as wide as it says so that nothing beside it
/// moves when its text changes.
pub fn section(ui: &mut egui::Ui, width: f32, add: impl FnOnce(&mut egui::Ui)) {
    let size = vec2(width, ui.available_height());
    ui.allocate_ui_with_layout(size, egui::Layout::top_down(egui::Align::Min), |ui| {
        ui.set_width(width);
        add(ui);
    });
}

/// An effect's name, which switches it on and off and is lit while on.
fn switch(ui: &mut egui::Ui, on: &mut bool, label: &str, colour: Color32, tip: &str) {
    let text = RichText::new(label)
        .strong()
        .color(if *on { Color32::BLACK } else { theme::TEXT });
    let button = Button::new(text).fill(if *on { colour } else { theme::ROW_LIGHT });
    if ui
        .add_sized([84.0, 24.0], button)
        .on_hover_text(tip)
        .clicked()
    {
        *on = !*on;
    }
}

struct Knob<'a> {
    label: &'a str,
    reading: String,
    range: RangeInclusive<f32>,
    default: f32,
    colour: Color32,
    tip: &'a str,
}

fn knob(ui: &mut egui::Ui, value: &mut f32, look: Knob) {
    let size = vec2(KNOB_WIDTH, STRIP_HEIGHT - 12.0);
    let layout = egui::Layout::top_down(egui::Align::Center);
    ui.allocate_ui_with_layout(size, layout, |ui| {
        ui.set_width(KNOB_WIDTH);
        gauges::ring_knob(
            ui,
            value,
            look.range,
            look.default,
            false,
            look.colour,
            KNOB_DIAMETER,
        )
        .on_hover_text(look.tip);
        ui.label(RichText::new(look.label).strong().size(12.0));
        ui.label(RichText::new(look.reading).color(theme::TEXT_DIM).small());
    });
}

fn percent(value: f32) -> String {
    format!("{:.0}%", value * 100.0)
}

/// How loud the input is, with a line where the gate opens.
pub fn level_meter(ui: &mut egui::Ui, level: f32, gate: f32) {
    let (rect, _) = ui.allocate_exact_size(METER, Sense::hover());
    ui.painter().rect_filled(rect, 2.0, theme::WELL);
    // 60 dB across, so a quiet voice still shows.
    let share = |level: f32| ((20.0 * level.max(1e-6).log10() + 60.0) / 60.0).clamp(0.0, 1.0);
    let mut lit = rect;
    lit.set_width(rect.width() * share(level));
    let colour = if level > 0.95 {
        theme::RECORD
    } else {
        theme::PLAYHEAD
    };
    ui.painter().rect_filled(lit, 2.0, colour);
    if gate > VOICE_GATE_OFF {
        let x = rect.left() + rect.width() * share(10f32.powf(gate / 20.0));
        ui.painter()
            .vline(x, rect.y_range(), theme::stroke(1.0, theme::TEXT));
    }
}

fn microphone_section(app: &mut FaderApp, ui: &mut egui::Ui) {
    section(ui, 170.0, |ui| {
        ui.label(RichText::new("VOICE").strong().color(theme::ACCENT));
        let level = app.voice.as_ref().map_or(0.0, |m| m.level);
        level_meter(ui, level, app.project.voice.gate);
        let (note, colour) = match app.shared.voice.notes() {
            Some((heard, target)) => (note_reading(heard, target), theme::TEXT),
            None => ("no note".to_string(), theme::TEXT_DIM),
        };
        ui.label(RichText::new(note).size(17.0).color(colour))
            .on_hover_text(
            "The note you are singing, how far off it is in cents, and the note it is pulled to",
        );
        let silent = app.voice.as_ref().is_some_and(|m| m.silence.is_silent());
        let (text, colour) = if silent {
            ("No sound from the mic: test", theme::RECORD)
        } else {
            ("Mic test and device", theme::TEXT)
        };
        let button = Button::new(RichText::new(text).color(colour).small());
        let tip = if silent {
            mic_test::SILENT_HELP
        } else {
            "See the microphone's level and pick which one to use. Wear headphones while you sing."
        };
        if ui.add(button).on_hover_text(tip).clicked() && app.mic_test.is_none() {
            app.toggle_mic_test();
        }
    });
}

/// "A5 -30 > A5": what is sung, how far off in cents, and where it goes.
fn note_reading(heard: f32, target: u8) -> String {
    let nearest = heard.round().clamp(0.0, 127.0);
    let cents = ((heard - nearest) * 100.0).round();
    format!(
        "{} {cents:+} > {}",
        widgets::note_name(nearest as u8),
        widgets::note_name(target)
    )
}

fn tune_section(voice: &mut VoiceSettings, ui: &mut egui::Ui) {
    let default = VoiceSettings::default().tune;
    let tune = &mut voice.tune;
    section(ui, 150.0, |ui| {
        let tip = "Pulls your singing onto the nearest note of the key and scale";
        switch(ui, &mut tune.on, "Pitch", TUNE_COLOUR, tip);
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("voice_key")
                .width(44.0)
                .selected_text(KEY_NAMES[usize::from(tune.key % 12)])
                .show_ui(ui, |ui| {
                    for (key, name) in KEY_NAMES.into_iter().enumerate() {
                        ui.selectable_value(&mut tune.key, key as u8, name);
                    }
                });
            ui.label(RichText::new("key").color(theme::TEXT_DIM).small());
        });
        egui::ComboBox::from_id_salt("voice_scale")
            .width(140.0)
            .selected_text(tune.scale.label())
            .show_ui(ui, |ui| {
                for scale in Scale::ALL {
                    ui.selectable_value(&mut tune.scale, scale, scale.label());
                }
            });
    });
    let look = Knob {
        label: "Speed",
        reading: percent(tune.speed),
        range: 0.0..=1.0,
        default: default.speed,
        colour: TUNE_COLOUR,
        tip: "Low is gentle and keeps your vibrato; 100% snaps to the note, for the robotic effect",
    };
    knob(ui, &mut tune.speed, look);
    let look = Knob {
        label: "Amount",
        reading: percent(tune.amount),
        range: 0.0..=1.0,
        default: default.amount,
        colour: TUNE_COLOUR,
        tip: "How much of the way to the note it goes",
    };
    knob(ui, &mut tune.amount, look);
}

fn vocoder_section(voice: &mut VoiceSettings, ui: &mut egui::Ui) {
    let default = VoiceSettings::default().vocoder;
    let vocoder = &mut voice.vocoder;
    section(ui, 128.0, |ui| {
        let tip = "Hold keys on the FLkey while you sing: they set the notes, your voice the words";
        switch(ui, &mut vocoder.on, "Vocoder", VOCODER_COLOUR, tip);
        ui.horizontal(|ui| {
            for wave in [Wave::Saw, Wave::Square] {
                ui.selectable_value(&mut vocoder.wave, wave, wave.label())
                    .on_hover_text("The synth that sings: a saw is bright, a square hollow");
            }
        });
        let (hint, colour) = if vocoder.on {
            ("Hold keys and sing", VOCODER_COLOUR)
        } else {
            ("Keys play channels", theme::TEXT_DIM)
        };
        ui.label(RichText::new(hint).color(colour).small());
    });
    let look = Knob {
        label: "Clarity",
        reading: percent(vocoder.clarity),
        range: 0.0..=1.0,
        default: default.clarity,
        colour: VOCODER_COLOUR,
        tip: "How much of your own S and T sounds come through, so the words are clear",
    };
    knob(ui, &mut vocoder.clarity, look);
}

/// Width of the song key column.
const KEY_WIDTH: f32 = 236.0;

/// The song's key, which the keys played for the vocoder can be kept to.
fn key_section(project: &mut fader_core::Project, ui: &mut egui::Ui) {
    section(ui, KEY_WIDTH, |ui| {
        ui.label(RichText::new("Song key").strong());
        ui.horizontal(|ui| widgets::song_key(ui, project));
        let no_key = project.key.scale == fader_core::singing::Scale::Chromatic;
        let hint = match (no_key, project.key_lock) {
            (true, _) => "Pick a scale to lock the keys to it",
            (false, true) => "Every key plays a note in the scale",
            (false, false) => "Keys play any note",
        };
        ui.label(RichText::new(hint).color(theme::TEXT_DIM).small());
    });
}

/// The gate and volume knobs; each comes with its default.
pub fn output_knobs(
    ui: &mut egui::Ui,
    (gate, gate_default): (&mut f32, f32),
    (level, level_default): (&mut f32, f32),
    level_tip: &str,
) {
    let look = Knob {
        label: "Gate",
        reading: if *gate <= VOICE_GATE_OFF {
            "off".to_string()
        } else {
            format!("{gate:.0} dB")
        },
        range: VOICE_GATE_OFF..=VOICE_GATE_MAX,
        default: gate_default,
        colour: theme::ACCENT,
        tip: "Anything quieter is silenced; the line on the meter shows where",
    };
    knob(ui, gate, look);
    let look = Knob {
        label: "Volume",
        reading: percent(*level),
        range: 0.0..=VOICE_MAX_LEVEL,
        default: level_default,
        colour: theme::ACCENT,
        tip: level_tip,
    };
    knob(ui, level, look);
}

/// Picks the mixer track the input plays through.
pub fn mixer_picker(
    ui: &mut egui::Ui,
    mixer: &[fader_core::MixTrack],
    chosen: &mut usize,
    tip: &str,
) {
    ui.label(
        RichText::new("Plays through")
            .color(theme::TEXT_DIM)
            .small(),
    );
    let name = |track: usize| mixer.get(track).map_or("Master", |t| t.name.as_str());
    egui::ComboBox::from_id_salt("voice_track")
        .width(120.0)
        .selected_text(name(*chosen))
        .show_ui(ui, |ui| {
            for track in 0..mixer.len() {
                ui.selectable_value(chosen, track, name(track));
            }
        })
        .response
        .on_hover_text(tip);
}

fn output_section(app: &mut FaderApp, ui: &mut egui::Ui) {
    let default = VoiceSettings::default();
    let voice = &mut app.project.voice;
    output_knobs(
        ui,
        (&mut voice.gate, default.gate),
        (&mut voice.level, default.level),
        "How loud your voice is, now and in the recorded pattern",
    );
    section(ui, 132.0, |ui| {
        let tip = "The mixer track whose effects your voice goes through, such as reverb";
        let project = &mut app.project;
        mixer_picker(ui, &project.mixer, &mut project.voice.mixer_track, tip);
        let hear = ui
            .checkbox(&mut app.config.voice_monitor, "Hear myself")
            .on_hover_text("Untick to record without your own voice in the headphones");
        if hear.changed() {
            app.send(Command::SetMonitor(app.config.voice_monitor));
            app.save_config();
        }
    });
}

/// How many bars to record; fixed while a take is running.
pub fn take_bars(ui: &mut egui::Ui, idle: bool, chosen: &mut u32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        ui.add_enabled_ui(idle, |ui| {
            for bars in VOICE_TAKE_BARS {
                ui.selectable_value(chosen, bars, bars.to_string());
            }
        });
        ui.label(RichText::new("bars").color(theme::TEXT_DIM).small());
    });
}

/// Moves takes earlier or later, in milliseconds. True once it is changed.
pub fn timing(ui: &mut egui::Ui, value: &mut f32, tip: &str) -> bool {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Timing").color(theme::TEXT_DIM).small());
        let timing = egui::DragValue::new(value)
            .range(TIMING_RANGE)
            .speed(0.5)
            .fixed_decimals(0)
            .suffix(" ms");
        let changed = ui.add(timing).on_hover_text(tip);
        changed.drag_stopped() || changed.lost_focus()
    })
    .inner
}

fn record_section(app: &mut FaderApp, ui: &mut egui::Ui) {
    section(ui, 200.0, |ui| {
        let progress = app.shared.voice.take.progress();
        let idle = progress == TakeProgress::Idle;
        take_bars(ui, idle, &mut app.project.voice.take_bars);
        if record_button(ui, progress, "Record voice", "Sing in")
            .on_hover_text("Records your voice, as it sounds here, in time with the music, and makes it a new pattern. Press again to cancel.")
            .clicked()
        {
            app.toggle_take();
        }
        let tip = "If recorded vocals play late, raise this; if they play early, lower it. It applies to the next take.";
        if timing(ui, &mut app.config.voice_timing, tip) {
            app.save_config();
        }
    });
}

/// The record button, which fills up as the take is recorded.
/// `rest` is its label at rest, and `ready` goes before the beats left.
pub fn record_button(
    ui: &mut egui::Ui,
    progress: TakeProgress,
    rest: &str,
    ready: &str,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(RECORD_BUTTON, Sense::click());
    let painter = ui.painter();
    let base = if response.hovered() {
        theme::EDGE
    } else {
        theme::ROW_LIGHT
    };
    painter.rect_filled(rect, 5.0, base);
    let (text, colour) = match progress {
        TakeProgress::Idle => (rest.to_string(), theme::TEXT),
        TakeProgress::Waiting(beats) => {
            painter.rect_stroke(rect.shrink(1.0), 5.0, theme::stroke(2.0, theme::RECORD));
            (format!("{ready} {:.0}", beats.ceil()), theme::RECORD)
        }
        TakeProgress::Recording(share) => {
            let mut done = rect;
            done.set_width(rect.width() * share.clamp(0.0, 1.0));
            painter.rect_filled(done, 5.0, theme::RECORD);
            ("Recording".to_string(), Color32::WHITE)
        }
    };
    painter.circle_filled(rect.left_center() + vec2(16.0, 0.0), 6.0, theme::RECORD);
    painter.text(
        rect.left_center() + vec2(32.0, 0.0),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(15.0),
        colour,
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_note_reading_names_the_note_and_how_far_off_it_is() {
        assert_eq!(note_reading(60.3, 60), "C5 +30 > C5");
        assert_eq!(note_reading(60.8, 62), "C#5 -20 > D5");
        assert_eq!(note_reading(57.0, 57), "A4 +0 > A4");
    }

    /// Records a bar from every input of a plugged-in amp, through the
    /// engine, into memory: `cargo test -p fader-app -- --ignored amp`
    #[test]
    #[ignore = "needs a guitar amp on USB"]
    fn a_plugged_in_amp_fills_a_stereo_take() {
        use fader_engine::{Garbage, Shared, Snapshot, VoiceTake};
        use std::sync::Arc;
        use std::time::{Duration, Instant};

        let inputs = crate::inputs::list();
        let amp = crate::inputs::find_amp(&inputs).expect("an amp");
        println!("found by itself: {}", amp.name);
        let brand = amp.name.split_whitespace().next().unwrap();
        for input in inputs.iter().filter(|i| i.name.starts_with(brand)) {
            let (out, mut handle) = crate::audio::start(Arc::new(Shared::new()));
            let out = out.expect("an audio output");
            let (amp, feed) = Microphone::open_amp(input).expect("the amp opens");
            let take = VoiceTake::guitar(1, out.delay + amp.delay, handle.rate);
            let project = fader_core::Project::new();
            for command in [
                Command::SetSnapshot(Box::new(Snapshot::new(project, vec![]))),
                Command::SetMonitor(false),
                Command::SetMic(Some(Box::new(feed))),
                Command::RecordVoice(Box::new(take)),
            ] {
                assert!(handle.commands.push(command).is_ok());
            }
            let started = Instant::now();
            let take = loop {
                assert!(started.elapsed() < Duration::from_secs(20), "no take");
                std::thread::sleep(Duration::from_millis(20));
                if let Ok(Garbage::Take(take)) = handle.garbage.pop() {
                    break take;
                }
            };
            let right = take.right.as_ref().expect("two sides");
            assert!(take.finished && take.audio.len() == right.len());
            let peak = |side: &[f32]| side.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            println!(
                "{}: {} frames, peak {:e} left, {:e} right",
                input.name,
                right.len(),
                peak(&take.audio),
                peak(right)
            );
        }
    }

    /// Plays a click on every beat and records what the microphone hears of
    /// it, to check that takes land on the beat on real devices. The output
    /// has to reach the input, by a cable or a virtual loopback:
    /// `cargo test -p fader-app -- --ignored loopback --nocapture`
    #[test]
    #[ignore = "needs the audio output looped back to the input"]
    fn loopback_takes_land_on_the_beat() {
        use fader_core::{Channel, Project};
        use fader_engine::{Garbage, Sample, Shared, Snapshot, VoiceTake};
        use std::sync::Arc;
        use std::time::{Duration, Instant};

        let mut project = Project::new();
        project.bpm = 120.0;
        project.voice.tune.on = false;
        project.voice.gate = VOICE_GATE_OFF;
        project.mixer[0].volume = 1.0;
        project.mixer[0].fx.limiter.on = false;
        project.add_channel(Channel::sampler("Click", None));
        project.channels[0].volume = 1.0;
        for step in [0, 4, 8, 12] {
            project.toggle_step(0, 0, step);
        }
        let click = Arc::new(Sample {
            data: vec![0.9; 200],
            rate: 48_000,
            stretch: 1.0,
        });
        let (out, mut handle) = crate::audio::start(Arc::new(Shared::new()));
        let out = out.expect("an audio output");
        let (microphone, feed) = Microphone::open(None).expect("an audio input");
        let delay = out.delay + microphone.delay;
        let take = VoiceTake::new(4, delay, handle.rate);
        for command in [
            Command::SetSnapshot(Box::new(Snapshot::new(project, vec![Some(click)]))),
            Command::SetMonitor(false),
            Command::SetMic(Some(Box::new(feed))),
            Command::RecordVoice(Box::new(take)),
        ] {
            assert!(handle.commands.push(command).is_ok());
        }
        let started = Instant::now();
        let take = loop {
            assert!(started.elapsed() < Duration::from_secs(20), "no take");
            std::thread::sleep(Duration::from_millis(20));
            if let Ok(Garbage::Take(take)) = handle.garbage.pop() {
                break take;
            }
        };
        let beat = handle.rate as usize / 2;
        let late: Vec<f32> = (1..16)
            .filter_map(|b| {
                let from = b * beat - beat / 2;
                let at = take.audio[from..from + beat]
                    .iter()
                    .position(|s| s.abs() > 0.2)?;
                Some((at as f32 - beat as f32 / 2.0) / handle.rate * 1000.0)
            })
            .collect();
        println!(
            "assumed delay {:.1} ms; clicks late by {late:.1?} ms",
            delay * 1000.0
        );
        assert_eq!(late.len(), 15, "every beat was heard");
        assert!(late.iter().all(|ms| ms.abs() < 12.0));
    }
}
