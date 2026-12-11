//! Live mode: two decks, as on a DJ controller. Each deck is a mixer insert
//! with eight pads holding patterns; a pad plays its pattern on the deck's
//! channels from the next launch line, and a crossfader blends the decks. On
//! the FLkey the top pad row is deck A and the bottom row deck B, knobs 1 to
//! 4 and 5 to 8 are each deck's filter, delay, reverb and volume, and the
//! modulation strip is the crossfader.

use crate::app::FaderApp;
use crate::live_control::{self, deck_knob, deck_state, pattern_place, set_deck_knob};
use crate::{theme, widgets};
use eframe::egui::{self, vec2, Align2, Color32, FontId, Rect, RichText, Sense};
use fader_core::live_set::{LaunchGrid, DECK_COUNT, DECK_PADS};
use fader_engine::Command;
use std::sync::atomic::Ordering;

const DECK_COLOURS: [Color32; DECK_COUNT] = [
    Color32::from_rgb(0x3f, 0xb8, 0xff),
    Color32::from_rgb(0xff, 0x5e, 0x8a),
];
const DECK_NAMES: [&str; DECK_COUNT] = ["A", "B"];
const PADS_PER_ROW: usize = 4;
const PAD_HEIGHT: f32 = 84.0;
const PAD_GAP: f32 = 10.0;
const PAD_ROUNDING: f32 = 12.0;
const MIDDLE_WIDTH: f32 = 190.0;
const KNOB_NAMES: [&str; 4] = ["Filter", "Delay", "Reverb", "Volume"];
/// How often a pattern waiting for the launch line flashes.
const BLINKS_PER_SECOND: f64 = 3.0;
/// How much of its colour an assigned pad that is not playing keeps.
const IDLE_SHADE: f32 = 0.35;
const PROGRESS_HEIGHT: f32 = 10.0;

enum Action {
    Press {
        deck: usize,
        pad: usize,
    },
    Assign {
        deck: usize,
        pad: usize,
        pattern: Option<usize>,
    },
    Edit(usize),
    StopDeck(usize),
    StopAll,
}

pub fn show(app: &mut FaderApp, ctx: &egui::Context) {
    if !app.view.live {
        return;
    }
    live_control::fill_empty_decks(app);
    let mut actions = Vec::new();
    egui::CentralPanel::default().show(ctx, |ui| {
        top_bar(app, ui, &mut actions);
        ui.add_space(6.0);
        let gap = ui.spacing().item_spacing.x;
        let width = ((ui.available_width() - MIDDLE_WIDTH - 2.0 * gap) / 2.0).max(240.0);
        let height = ui.available_height();
        let column = egui::Layout::top_down(egui::Align::Min);
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(vec2(width, height), column, |ui| {
                deck(app, ui, 0, &mut actions)
            });
            ui.allocate_ui_with_layout(vec2(MIDDLE_WIDTH, height), column, |ui| middle(app, ui));
            ui.allocate_ui_with_layout(vec2(width, height), column, |ui| {
                deck(app, ui, 1, &mut actions)
            });
        });
    });
    for action in actions {
        apply(app, action);
    }
    if app.is_playing() {
        // Keeps the progress bars moving and waiting pads flashing.
        ctx.request_repaint();
    }
}

fn apply(app: &mut FaderApp, action: Action) {
    match action {
        Action::Press { deck, pad } => live_control::press(app, deck, pad),
        Action::Assign { deck, pad, pattern } => {
            app.project.live.decks[deck].pads[pad] = pattern;
        }
        Action::Edit(pattern) => {
            app.view.pattern = pattern;
            app.view.live = false;
            app.view.show_piano = true;
        }
        Action::StopDeck(deck) => live_control::stop_deck(app, deck),
        Action::StopAll => app.send(Command::StopClips),
    }
}

fn top_bar(app: &mut FaderApp, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("LIVE").strong().color(theme::ACCENT));
        ui.separator();
        ui.label(RichText::new("Launch on").color(theme::TEXT_DIM));
        for grid in LaunchGrid::ALL {
            let chosen = app.project.live.grid == grid;
            if ui.selectable_label(chosen, grid.label()).clicked() {
                app.project.live.grid = grid;
            }
        }
        ui.separator();
        if ui.button("■ Stop all").clicked() {
            actions.push(Action::StopAll);
        }
        let hint = "Click a pad to launch it · right-click to choose its pattern";
        ui.label(RichText::new(hint).color(theme::TEXT_DIM).small());
    });
}

fn deck(app: &mut FaderApp, ui: &mut egui::Ui, deck: usize, actions: &mut Vec<Action>) {
    let colour = DECK_COLOURS[deck];
    egui::Frame::group(ui.style())
        .fill(theme::PANEL)
        .stroke(theme::stroke(1.0, colour.gamma_multiply(0.5)))
        .rounding(10.0)
        .inner_margin(12.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            deck_header(app, ui, deck, actions);
            ui.add_space(8.0);
            progress(app, ui, deck);
            ui.add_space(10.0);
            pads(app, ui, deck, actions);
            ui.add_space(12.0);
            knobs(app, ui, deck);
        });
}

fn deck_header(app: &mut FaderApp, ui: &mut egui::Ui, deck: usize, actions: &mut Vec<Action>) {
    let (playing, queued) = deck_state(app, deck);
    ui.horizontal(|ui| {
        let tag = RichText::new(format!(" {} ", DECK_NAMES[deck]))
            .size(20.0)
            .strong()
            .color(Color32::BLACK)
            .background_color(DECK_COLOURS[deck]);
        ui.label(tag);
        let name = playing
            .and_then(|p| app.project.patterns.get(p))
            .map_or("Stopped", |p| p.name.as_str());
        ui.vertical(|ui| {
            ui.label(RichText::new(name).size(17.0).strong());
            if let Some(next) = queued.and_then(|p| app.project.patterns.get(p)) {
                let text = format!("next: {}", next.name);
                ui.label(RichText::new(text).color(theme::ACCENT).small());
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("■").on_hover_text("Stop this deck").clicked() {
                actions.push(Action::StopDeck(deck));
            }
            insert_picker(app, ui, deck);
        });
    });
}

/// Which mixer insert the deck is: the channels routed there play on it.
fn insert_picker(app: &mut FaderApp, ui: &mut egui::Ui, deck: usize) {
    let current = app.project.live.decks[deck].track;
    // Two decks on one insert would play the same channels and fight over
    // its gain, so the other deck's insert is not offered.
    let other = app.project.live.decks[1 - deck].track;
    let name = |track: usize| {
        app.project
            .mixer
            .get(track)
            .map_or_else(|| format!("Insert {track}"), |t| t.name.clone())
    };
    let mut chosen = current;
    egui::ComboBox::from_id_salt(("deck_insert", deck))
        .selected_text(name(current))
        .show_ui(ui, |ui| {
            for track in (1..app.project.mixer.len()).filter(|&t| t != other) {
                ui.selectable_value(&mut chosen, track, name(track));
            }
        })
        .response
        .on_hover_text("The mixer insert this deck plays: every channel routed to it");
    app.project.live.decks[deck].track = chosen;
}

/// Where the deck is in its pattern, with a line at each bar.
fn progress(app: &FaderApp, ui: &mut egui::Ui, deck: usize) {
    let (playing, _) = deck_state(app, deck);
    let (rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), PROGRESS_HEIGHT), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 5.0, theme::WELL);
    let Some(pattern) = playing.and_then(|p| app.project.patterns.get(p)) else {
        return;
    };
    let length = pattern.ticks().max(1);
    let tick = app.shared.tick.load(Ordering::Relaxed);
    let done = (tick % length) as f32 / length as f32;
    let mut filled = rect;
    filled.set_width(rect.width() * done);
    painter.rect_filled(filled, 5.0, DECK_COLOURS[deck]);
    for bar in 1..pattern.bars {
        let x = rect.left() + rect.width() * bar as f32 / pattern.bars as f32;
        painter.vline(x, rect.y_range(), theme::stroke(1.0, theme::WELL));
    }
}

fn pads(app: &FaderApp, ui: &mut egui::Ui, deck: usize, actions: &mut Vec<Action>) {
    let blink = (ui.input(|i| i.time) * BLINKS_PER_SECOND) as i64 % 2 == 0;
    let (playing, queued) = deck_state(app, deck);
    let width = (ui.available_width() - PAD_GAP * (PADS_PER_ROW - 1) as f32) / PADS_PER_ROW as f32;
    for row in 0..DECK_PADS / PADS_PER_ROW {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = PAD_GAP;
            for column in 0..PADS_PER_ROW {
                let pad = row * PADS_PER_ROW + column;
                let pattern = app.project.live.decks[deck].pads[pad];
                let look = PadLook {
                    pattern,
                    playing: pattern.is_some() && pattern == playing,
                    queued: pattern.is_some() && pattern == queued && blink,
                };
                let response = pad_button(app, ui, vec2(width, PAD_HEIGHT), deck, pad, &look);
                if response.clicked() {
                    actions.push(Action::Press { deck, pad });
                }
                response.context_menu(|ui| pad_menu(app, ui, deck, pad, pattern, actions));
            }
        });
        ui.add_space(PAD_GAP - ui.spacing().item_spacing.y);
    }
}

struct PadLook {
    pattern: Option<usize>,
    playing: bool,
    queued: bool,
}

fn pad_button(
    app: &FaderApp,
    ui: &mut egui::Ui,
    size: egui::Vec2,
    deck: usize,
    pad: usize,
    look: &PadLook,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let painter = ui.painter();
    let Some(pattern) = look.pattern else {
        painter.rect_stroke(rect, PAD_ROUNDING, theme::stroke(1.0, theme::EDGE));
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "+",
            FontId::proportional(18.0),
            theme::TEXT_DIM,
        );
        return response.on_hover_text("Right-click to put a pattern on this pad");
    };
    let colour = widgets::palette_colour(pattern_place(app, deck, pattern));
    let fill = if look.playing {
        colour
    } else {
        colour.gamma_multiply(IDLE_SHADE)
    };
    painter.rect_filled(rect, PAD_ROUNDING, fill);
    if look.queued {
        painter.rect_stroke(rect.shrink(1.0), PAD_ROUNDING, theme::stroke(3.0, colour));
    }
    if response.hovered() {
        painter.rect_stroke(rect, PAD_ROUNDING, theme::stroke(1.0, theme::TEXT));
    }
    let text = if look.playing {
        Color32::BLACK
    } else {
        theme::TEXT
    };
    let name = app
        .project
        .patterns
        .get(pattern)
        .map_or("?", |p| p.name.as_str());
    painter.text(
        rect.left_bottom() + vec2(10.0, -10.0),
        Align2::LEFT_BOTTOM,
        name,
        FontId::proportional(13.0),
        text,
    );
    painter.text(
        rect.left_top() + vec2(10.0, 8.0),
        Align2::LEFT_TOP,
        (pad + 1).to_string(),
        FontId::proportional(10.0),
        text.gamma_multiply(0.6),
    );
    response
}

fn pad_menu(
    app: &FaderApp,
    ui: &mut egui::Ui,
    deck: usize,
    pad: usize,
    current: Option<usize>,
    actions: &mut Vec<Action>,
) {
    ui.label(
        RichText::new("Pattern on this pad")
            .color(theme::TEXT_DIM)
            .small(),
    );
    for (index, pattern) in app.project.patterns.iter().enumerate() {
        if ui
            .selectable_label(current == Some(index), &pattern.name)
            .clicked()
        {
            actions.push(Action::Assign {
                deck,
                pad,
                pattern: Some(index),
            });
            ui.close_menu();
        }
    }
    ui.separator();
    if let Some(pattern) = current {
        if ui.button("Edit in piano roll").clicked() {
            actions.push(Action::Edit(pattern));
            ui.close_menu();
        }
        if ui.button("Clear pad").clicked() {
            actions.push(Action::Assign {
                deck,
                pad,
                pattern: None,
            });
            ui.close_menu();
        }
    }
}

fn knobs(app: &mut FaderApp, ui: &mut egui::Ui, deck: usize) {
    let first_knob = deck * KNOB_NAMES.len() + 1;
    ui.columns(KNOB_NAMES.len(), |columns| {
        for (knob, ui) in columns.iter_mut().enumerate() {
            ui.vertical_centered(|ui| {
                let label = format!("K{}", first_knob + knob);
                ui.label(RichText::new(label).color(theme::TEXT_DIM).small());
                let mut value = deck_knob(app, deck, knob as u8);
                let tip = KNOB_NAMES[knob];
                if widgets::knob(ui, &mut value, 0.0..=1.0, 1.0, tip).changed() {
                    set_deck_knob(app, deck, knob as u8, value);
                }
                ui.label(KNOB_NAMES[knob]);
            });
        }
    });
}

/// The two decks' meters and the crossfader between them.
fn middle(app: &mut FaderApp, ui: &mut egui::Ui) {
    egui::Frame::group(ui.style())
        .fill(theme::PANEL)
        .rounding(10.0)
        .inner_margin(12.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("MIXER").color(theme::TEXT_DIM).small());
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.add_space(ui.available_width() / 2.0 - 40.0);
                    for deck in 0..DECK_COUNT {
                        let track = app.project.live.decks[deck].track;
                        let level = app.peaks.get(track).copied().unwrap_or(0.0);
                        ui.vertical(|ui| {
                            widgets::meter(ui, level, vec2(14.0, 200.0));
                            ui.label(RichText::new(DECK_NAMES[deck]).color(DECK_COLOURS[deck]));
                        });
                        ui.add_space(20.0);
                    }
                });
                ui.add_space(16.0);
                crossfader(app, ui);
            });
        });
}

fn crossfader(app: &mut FaderApp, ui: &mut egui::Ui) {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, 28.0), Sense::click_and_drag());
    if let Some(pointer) = response.interact_pointer_pos() {
        app.project.live.crossfade = ((pointer.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
    }
    if response.double_clicked() {
        app.project.live.crossfade = 0.5;
    }
    let painter = ui.painter();
    let groove = Rect::from_center_size(rect.center(), vec2(width, 8.0));
    painter.rect_filled(groove, 4.0, theme::WELL);
    let x = rect.left() + rect.width() * app.project.live.crossfade;
    let handle = Rect::from_center_size(egui::pos2(x, rect.center().y), vec2(14.0, 26.0));
    painter.rect_filled(handle, 4.0, theme::TEXT);
    ui.horizontal(|ui| {
        ui.label(RichText::new("A").color(DECK_COLOURS[0]).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new("B").color(DECK_COLOURS[1]).strong());
        });
    });
    let hint = "Crossfader · FLkey mod strip · double-click to centre";
    ui.label(RichText::new(hint).color(theme::TEXT_DIM).small());
}
