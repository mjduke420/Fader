//! Live mode's window: rack channels across the top, patterns in rows under
//! them. Click a cell to loop that pattern on that channel from the next
//! bar; the button at the left of a row launches the whole row together.

use crate::app::FaderApp;
use crate::{theme, widgets};
use eframe::egui::{self, vec2, Align2, Color32, FontId, Rect, RichText, Sense};
use fader_engine::{Command, Queued};

const CELL: egui::Vec2 = vec2(96.0, 22.0);
const ROW_BUTTON: egui::Vec2 = vec2(110.0, 22.0);
const ROUNDING: f32 = 3.0;
/// How often a pattern waiting for the bar flashes.
const BLINKS_PER_SECOND: f64 = 3.0;
/// How much of its colour a pattern that is not playing keeps.
const IDLE_SHADE: f32 = 0.4;

enum Action {
    /// Play a pattern on a channel, or stop the channel with `None`.
    Launch {
        channel: usize,
        pattern: Option<usize>,
    },
    Row(usize),
    StopAll,
    /// Open a cell in the piano roll.
    Edit {
        channel: usize,
        pattern: usize,
    },
    Select(usize),
}

pub fn show(app: &mut FaderApp, ctx: &egui::Context) {
    if !app.view.live {
        return;
    }
    let mut action = None;
    let mut open = true;
    egui::Window::new("Live")
        .open(&mut open)
        .default_pos([250.0, 110.0])
        .default_size([640.0, 300.0])
        .resizable(true)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui.button("■ Stop all").clicked() {
                    action = Some(Action::StopAll);
                }
                let hint = "Click a pattern to loop it from the next bar. \
                            Double-click to edit it.";
                ui.label(RichText::new(hint).color(theme::TEXT_DIM).small());
            });
            egui::ScrollArea::both()
                .auto_shrink([false, false])
                .show(ui, |ui| grid(app, ui, &mut action));
        });
    if let Some(action) = action {
        apply(app, action);
    }
    // Closing the window goes back to pattern mode.
    app.view.live = open;
    if app.is_playing() {
        // Keeps waiting patterns flashing.
        ctx.request_repaint();
    }
}

fn apply(app: &mut FaderApp, action: Action) {
    match action {
        Action::Launch { channel, pattern } => {
            app.send(Command::Launch { channel, pattern });
            app.view.selected = channel;
            if let Some(pattern) = pattern {
                app.view.pattern = pattern;
            }
        }
        Action::Row(pattern) => {
            app.send(Command::LaunchRow(pattern));
            app.view.pattern = pattern;
        }
        Action::StopAll => app.send(Command::StopClips),
        Action::Edit { channel, pattern } => {
            app.view.selected = channel;
            app.view.pattern = pattern;
            app.view.show_piano = true;
        }
        Action::Select(channel) => app.view.selected = channel,
    }
}

fn grid(app: &FaderApp, ui: &mut egui::Ui, action: &mut Option<Action>) {
    let blink = (ui.input(|i| i.time) * BLINKS_PER_SECOND) as i64 % 2 == 0;
    let channels = app.project.channels.len();
    egui::Grid::new("live_grid")
        .spacing(vec2(3.0, 3.0))
        .show(ui, |ui| {
            ui.allocate_space(ROW_BUTTON);
            for channel in 0..channels {
                if header(app, ui, channel) {
                    *action = Some(Action::Select(channel));
                }
            }
            ui.end_row();
            for pattern in 0..app.project.patterns.len() {
                let name = app.project.patterns[pattern].name.as_str();
                let row = ui
                    .add_sized(
                        ROW_BUTTON,
                        egui::Button::new(format!("▶ {name}")).truncate(),
                    )
                    .on_hover_text("Play this whole row from the next bar");
                if row.clicked() {
                    *action = Some(Action::Row(pattern));
                }
                for channel in 0..channels {
                    if let Some(chosen) = cell(app, ui, channel, pattern, blink) {
                        *action = Some(chosen);
                    }
                }
                ui.end_row();
            }
            ui.label(RichText::new("Stop").color(theme::TEXT_DIM));
            for channel in 0..channels {
                let stop = ui
                    .add_sized(CELL, egui::Button::new("■"))
                    .on_hover_text("Stop this channel at the next bar");
                if stop.clicked() {
                    *action = Some(Action::Launch {
                        channel,
                        pattern: None,
                    });
                }
            }
            ui.end_row();
        });
}

fn label(ui: &egui::Ui, rect: Rect, text: &str, colour: Color32) {
    ui.painter().with_clip_rect(rect).text(
        rect.left_center() + vec2(5.0, 0.0),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(11.0),
        colour,
    );
}

/// A channel's name in its colour; true when clicked.
fn header(app: &FaderApp, ui: &mut egui::Ui, channel: usize) -> bool {
    let (rect, response) = ui.allocate_exact_size(CELL, Sense::click());
    let colour = widgets::channel_colour(&app.project, channel);
    ui.painter().rect_filled(rect, ROUNDING, colour);
    if app.view.selected == channel {
        ui.painter()
            .rect_stroke(rect, ROUNDING, theme::stroke(1.5, Color32::WHITE));
    }
    label(
        ui,
        rect,
        &app.project.channels[channel].name,
        Color32::BLACK,
    );
    response.clicked()
}

/// How a cell looks, from what its channel is playing and waiting to play.
#[derive(Debug, PartialEq, Eq)]
struct CellState {
    /// The channel is looping this pattern.
    playing: bool,
    /// Something happens to this cell at the next bar: it starts or stops.
    waiting: bool,
}

fn cell_state(pattern: usize, playing: Option<usize>, queued: Queued) -> CellState {
    let playing = playing == Some(pattern);
    let waiting = match queued {
        Queued::Nothing => false,
        Queued::Play(next) => (next == pattern) != playing,
        Queued::Stop => playing,
    };
    CellState { playing, waiting }
}

fn cell(
    app: &FaderApp,
    ui: &mut egui::Ui,
    channel: usize,
    pattern: usize,
    blink: bool,
) -> Option<Action> {
    let (rect, response) = ui.allocate_exact_size(CELL, Sense::click());
    let filled = !app.project.patterns[pattern].notes(channel).is_empty();
    let live = &app.shared.live;
    let state = cell_state(pattern, live.playing(channel), live.queued(channel));
    let colour = widgets::channel_colour(&app.project, channel);
    let fill = match (filled, state.playing) {
        (false, _) => theme::WELL,
        (true, true) => colour,
        (true, false) => colour.gamma_multiply(IDLE_SHADE),
    };
    ui.painter().rect_filled(rect, ROUNDING, fill);
    if (state.playing && !state.waiting) || (state.waiting && blink) {
        ui.painter()
            .rect_stroke(rect, ROUNDING, theme::stroke(1.5, Color32::WHITE));
    }
    if filled {
        let text = format!("▶ {}", app.project.patterns[pattern].name);
        let text_colour = if state.playing {
            Color32::BLACK
        } else {
            Color32::WHITE
        };
        label(ui, rect, &text, text_colour);
    } else {
        label(ui, rect, "■", theme::TEXT_DIM);
    }
    let hint = if filled {
        "Loop this pattern on this channel from the next bar"
    } else {
        "Empty: stops this channel at the next bar. Double-click to write notes."
    };
    let response = response.on_hover_text(hint);
    if response.double_clicked() {
        Some(Action::Edit { channel, pattern })
    } else if response.clicked() {
        Some(Action::Launch {
            channel,
            pattern: filled.then_some(pattern),
        })
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cell_shows_what_plays_and_what_waits_for_the_bar() {
        let state = |playing, queued| cell_state(1, playing, queued);
        let shows = |playing, waiting| CellState { playing, waiting };
        assert_eq!(state(None, Queued::Nothing), shows(false, false));
        assert_eq!(state(Some(1), Queued::Nothing), shows(true, false));
        assert_eq!(state(None, Queued::Play(1)), shows(false, true));
        // Another pattern takes over, or the channel stops: this one is leaving.
        assert_eq!(state(Some(1), Queued::Play(2)), shows(true, true));
        assert_eq!(state(Some(1), Queued::Stop), shows(true, true));
        assert_eq!(state(Some(2), Queued::Stop), shows(false, false));
        assert_eq!(state(Some(1), Queued::Play(1)), shows(true, false));
    }
}
