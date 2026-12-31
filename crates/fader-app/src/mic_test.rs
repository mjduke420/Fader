//! The microphone test: which input to use, a large level meter, and in
//! plain words whether the level is right.

use crate::app::FaderApp;
use crate::inputs::{self, InputChoice};
use crate::recorder::{open_exact, open_input, Input};
use crate::theme;
use eframe::egui::{self, vec2, Align2, Color32, RichText, Sense};
use std::time::{Duration, Instant};

pub const NOTHING_RECORDED: &str =
    "The microphone sent complete silence, so nothing was recorded. Press Test to check it.";
pub const SILENT_HELP: &str = "The microphone is connected but sends complete silence, not even background noise. It may be muted. If it is an Elgato Wave that also plays your sound, it can get stuck like this: unplug it, plug it back in, and start recording before anything plays through it.";
pub const NO_GUITAR_RECORDED: &str =
    "The amp sent complete silence, so nothing was recorded. Check its volume and the guitar's.";
pub const AMP_SILENT_HELP: &str = "The amp is connected but sends nothing. That is normal while you are not playing, if its noise suppressor is on. If playing does not move the meter, check the guitar's volume, the amp's, and its USB level in Boss Tone Studio.";

/// Exact silence for this long means the microphone is muted or stuck.
const SILENT_AFTER: Duration = Duration::from_millis(1500);
/// How long the loudest moment stays marked, and counts in the verdict.
const HOLD: Duration = Duration::from_secs(3);
/// The bottom of the meter, in dB.
const FLOOR: f32 = -60.0;
/// Below the first there is only the room; from the second a voice is loud
/// enough; from the third it is close to distorting.
const VOICE_FROM: f32 = -45.0;
const GOOD_FROM: f32 = -24.0;
const HOT_FROM: f32 = -3.0;
const METER_FALL: f32 = 0.88;
const METER: egui::Vec2 = vec2(420.0, 26.0);
/// Frames in the input's buffer.
const BUFFER_FRAMES: u32 = 1024;

/// Notices when a microphone gives exact silence, which a live one never
/// does: there is always a little noise.
pub struct SilenceWatch {
    last_sound: Instant,
}

impl SilenceWatch {
    pub fn new() -> Self {
        Self {
            last_sound: Instant::now(),
        }
    }

    pub fn heard(&mut self, peak: f32) {
        if peak > 0.0 {
            self.last_sound = Instant::now();
        }
    }

    pub fn is_silent(&self) -> bool {
        self.last_sound.elapsed() > SILENT_AFTER
    }
}

pub struct MicTest {
    /// For the guitar amp instead of the microphone.
    pub for_amp: bool,
    /// The amp being listened to.
    amp: Option<InputChoice>,
    input: Result<Input, String>,
    devices: Vec<InputChoice>,
    silence: SilenceWatch,
    level: f32,
    loudest: f32,
    loudest_at: Instant,
}

impl MicTest {
    pub fn open(choice: Option<&InputChoice>) -> Self {
        let input = open_input(choice, Some(BUFFER_FRAMES)).or_else(|_| open_input(choice, None));
        Self::with(input, false, None)
    }

    /// The same for the amp, or just the list to pick it from.
    pub fn open_amp(choice: Option<&InputChoice>) -> Self {
        let input = match choice {
            Some(choice) => {
                open_exact(choice, Some(BUFFER_FRAMES)).or_else(|_| open_exact(choice, None))
            }
            None => Err("Plug the amp in by USB and press Rescan, or pick its input above.".into()),
        };
        Self::with(input, true, choice.cloned())
    }

    fn with(input: Result<Input, String>, for_amp: bool, amp: Option<InputChoice>) -> Self {
        Self {
            for_amp,
            amp,
            input,
            devices: inputs::list(),
            silence: SilenceWatch::new(),
            level: 0.0,
            loudest: 0.0,
            loudest_at: Instant::now(),
        }
    }

    /// Takes in what the microphone heard since the last frame. Only its
    /// level is kept.
    fn listen(&mut self) {
        let Ok(input) = &mut self.input else {
            return;
        };
        let mut peak = 0.0f32;
        while let Ok(sample) = input.incoming.pop() {
            peak = peak.max(sample.abs());
        }
        self.silence.heard(peak);
        self.level = peak.max(self.level * METER_FALL);
        if peak >= self.loudest || self.loudest_at.elapsed() > HOLD {
            self.loudest = peak;
            self.loudest_at = Instant::now();
        }
    }
}

fn decibels(level: f32) -> f32 {
    20.0 * level.max(1e-6).log10()
}

/// What the loudest recent moment says about the microphone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    Silent,
    OnlyNoise,
    Quiet,
    Good,
    TooLoud,
}

fn verdict(loudest: f32, silent: bool) -> Verdict {
    if silent {
        return Verdict::Silent;
    }
    match decibels(loudest) {
        db if db >= HOT_FROM => Verdict::TooLoud,
        db if db >= GOOD_FROM => Verdict::Good,
        db if db >= VOICE_FROM => Verdict::Quiet,
        _ => Verdict::OnlyNoise,
    }
}

impl Verdict {
    fn words(self, for_amp: bool) -> (&'static str, Color32) {
        match self {
            Verdict::Silent if for_amp => ("No signal: play something", theme::TEXT),
            Verdict::OnlyNoise if for_amp => {
                ("It works. Now play as hard as you will", theme::TEXT)
            }
            Verdict::Quiet if for_amp => ("Quiet: turn the amp's USB level up", theme::ACCENT),
            Verdict::TooLoud if for_amp => {
                ("Too loud: turn the amp's USB level down", theme::RECORD)
            }
            Verdict::Silent => ("No sound at all", theme::RECORD),
            Verdict::OnlyNoise => (
                "It works. Now sing or talk as loud as you will",
                theme::TEXT,
            ),
            Verdict::Quiet => (
                "Quiet: move closer or turn the microphone up",
                theme::ACCENT,
            ),
            Verdict::Good => ("Good level", theme::SIGNAL),
            Verdict::TooLoud => (
                "Too loud: turn the microphone down or move back",
                theme::RECORD,
            ),
        }
    }
}

pub fn show(app: &mut FaderApp, ctx: &egui::Context) {
    let Some(mut test) = app.mic_test.take() else {
        return;
    };
    test.listen();
    let mut open = true;
    let for_amp = test.for_amp;
    let mut chosen = if for_amp {
        test.amp.clone()
    } else {
        app.config.input.clone()
    };
    let before = chosen.clone();
    let title = if for_amp {
        "Amp level"
    } else {
        "Microphone test"
    };
    let mut rescan = false;
    egui::Window::new(title)
        .open(&mut open)
        .resizable(false)
        .default_pos([480.0, 180.0])
        .show(ctx, |ui| {
            ui.set_width(METER.x);
            rescan = device_row(ui, &test.devices, &mut chosen, for_amp);
            ui.add_space(8.0);
            match &test.input {
                Ok(input) => {
                    ui.label(
                        RichText::new(format!("Listening to {}", input.device))
                            .color(theme::TEXT_DIM)
                            .small(),
                    );
                    meter(ui, test.level, test.loudest);
                    ui.add_space(6.0);
                    let silent = test.silence.is_silent();
                    let (words, colour) = verdict(test.loudest, silent).words(for_amp);
                    ui.label(
                        RichText::new(words)
                            .size(crate::theme::LARGE)
                            .strong()
                            .color(colour),
                    );
                    let help = if silent && for_amp {
                        AMP_SILENT_HELP
                    } else if silent {
                        SILENT_HELP
                    } else {
                        "Aim for the green part. Nothing is being recorded."
                    };
                    ui.label(RichText::new(help).color(theme::TEXT_DIM));
                }
                Err(e) => {
                    ui.label(RichText::new(e).color(theme::RECORD));
                }
            }
        });
    if for_amp {
        if chosen != before {
            app.choose_amp(chosen);
            rescan = true;
        }
        if rescan {
            test = MicTest::open_amp(app.amp_choice().as_ref());
        }
    } else {
        if chosen != before {
            app.choose_input(chosen);
            rescan = true;
        }
        if rescan {
            test = MicTest::open(app.config.input.as_ref());
        }
    }
    if open {
        app.mic_test = Some(test);
    }
}

/// The list of inputs. Returns whether to look for them again.
fn device_row(
    ui: &mut egui::Ui,
    devices: &[InputChoice],
    chosen: &mut Option<InputChoice>,
    for_amp: bool,
) -> bool {
    let none = if for_amp {
        "Pick the amp's input"
    } else {
        "System default"
    };
    ui.horizontal(|ui| {
        let current = chosen.as_ref().map_or(none, |c| c.name.as_str()).to_owned();
        egui::ComboBox::from_id_salt("mic_device")
            .width(330.0)
            .selected_text(current)
            .show_ui(ui, |ui| {
                // The default is a microphone, so an amp has to be picked.
                if !for_amp {
                    crate::widgets::pick_value(ui, chosen, None, none);
                }
                for device in devices {
                    crate::widgets::pick_value(ui, chosen, Some(device.clone()), &device.name);
                }
            });
        ui.button("Rescan")
            .on_hover_text("Look again after plugging something in")
            .clicked()
    })
    .inner
}

/// A wide meter: coloured by how loud is right, with the loudest recent
/// moment marked and written out.
fn meter(ui: &mut egui::Ui, level: f32, loudest: f32) {
    let (rect, _) = ui.allocate_exact_size(METER, Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, crate::theme::ROUNDING, theme::WELL);
    let x = |db: f32| rect.left() + rect.width() * ((db - FLOOR) / -FLOOR).clamp(0.0, 1.0);
    let zones = [
        (FLOOR, GOOD_FROM, theme::ACCENT),
        (GOOD_FROM, HOT_FROM, theme::SIGNAL),
        (HOT_FROM, 0.0, theme::RECORD),
    ];
    let now = x(decibels(level));
    for (from, to, colour) in zones {
        let zone = rect.with_min_x(x(from)).with_max_x(x(to));
        painter.rect_filled(zone, 0.0, colour.gamma_multiply(0.12));
        if now > zone.left() {
            painter.rect_filled(zone.with_max_x(now.min(zone.right())), 0.0, colour);
        }
    }
    let loudest = decibels(loudest);
    if loudest > FLOOR {
        painter.vline(
            x(loudest),
            rect.y_range(),
            theme::stroke(2.0, Color32::WHITE),
        );
        painter.text(
            rect.right_center() - vec2(8.0, 0.0),
            Align2::RIGHT_CENTER,
            format!("{loudest:.0} dB"),
            crate::theme::font(crate::theme::BODY),
            theme::TEXT,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_verdict_follows_the_loudest_moment() {
        let at = |db: f32| verdict(10f32.powf(db / 20.0), false);
        assert_eq!(at(-70.0), Verdict::OnlyNoise);
        assert_eq!(at(-35.0), Verdict::Quiet);
        assert_eq!(at(-12.0), Verdict::Good);
        assert_eq!(at(-1.0), Verdict::TooLoud);
        assert_eq!(verdict(0.0, true), Verdict::Silent);
    }

    #[test]
    fn exact_silence_is_noticed_and_any_sound_clears_it() {
        let mut watch = SilenceWatch::new();
        assert!(!watch.is_silent(), "it gets a moment to start");
        watch.last_sound = Instant::now() - SILENT_AFTER * 2;
        watch.heard(0.0);
        assert!(watch.is_silent());
        watch.heard(1e-6);
        assert!(!watch.is_silent());
    }
}
