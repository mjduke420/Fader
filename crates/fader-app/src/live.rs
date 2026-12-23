//! Live mode: two decks, as on a DJ controller. Each deck is a mixer insert
//! with eight pads holding patterns; a pad plays its pattern on the deck's
//! channels from the next launch line, and a crossfader blends the decks. On
//! the FLkey the left half of the pads is deck A and the right half deck B, knobs 1 to
//! 4 and 5 to 8 are each deck's filter, delay, reverb and volume, and the
//! modulation strip is the crossfader.

use crate::app::{edit_audio_menu, FaderApp};
use crate::live_control::{self, deck_knob, deck_state, pattern_place, set_deck_knob, DeckKnob};
use crate::{gauges, theme, widgets};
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
const MIDDLE_WIDTH: f32 = 240.0;
/// How often a pattern waiting for the launch line flashes.
const BLINKS_PER_SECOND: f64 = 3.0;
/// How much of its colour an assigned pad that is not playing keeps.
const IDLE_SHADE: f32 = 0.12;
/// How much colour the top of a waiting pad has, fading down to IDLE_SHADE.
const IDLE_TOP: f32 = 0.42;
const KNOB_DIAMETER: f32 = 46.0;
/// Size of each deck's volume ladder in the middle.
const DECK_FADER: egui::Vec2 = vec2(64.0, 230.0);
/// Height of a row in the pattern list.
const LIST_ROW: f32 = 36.0;
/// Height of a deck's waveform.
const WAVE_HEIGHT: f32 = 110.0;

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
    /// Trim or chop the recording a channel plays in a pattern.
    EditAudio {
        pattern: usize,
        channel: usize,
    },
    ToggleOnce {
        deck: usize,
        pad: usize,
    },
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
        ui.add_space(10.0);
        pattern_list(app, ui);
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
        Action::Press { deck, pad } => live_control::deck_pad_pressed(app, deck, pad),
        Action::Assign { deck, pad, pattern } => {
            app.project.live.decks[deck].pads[pad] = pattern;
        }
        Action::Edit(pattern) => {
            app.view.pattern = pattern;
            app.view.live = false;
            app.view.show_piano = true;
        }
        Action::EditAudio { pattern, channel } => app.edit_pattern_audio(pattern, channel),
        Action::ToggleOnce { deck, pad } => live_control::toggle_one_shot(app, deck, pad),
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
        let hint =
            "Click a pad to launch it, again to stop it · right-click for its pattern and one-shot";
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
            waveform(app, ui, deck);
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
        // The cued pattern sits on the same line, so cueing one does not
        // make the header taller and shift the deck down.
        ui.label(RichText::new(name).size(17.0).strong());
        if let Some(next) = queued.and_then(|p| app.project.patterns.get(p)) {
            let text = format!("next: {}", next.name);
            ui.label(RichText::new(text).size(13.0).color(theme::ACCENT));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("■").on_hover_text("Stop this deck").clicked() {
                actions.push(Action::StopDeck(deck));
            }
        });
    });
}

/// The deck's pattern as a waveform, with a line at each bar and the
/// playhead. While stopped it shows, dimmed, what would play.
fn waveform(app: &mut FaderApp, ui: &mut egui::Ui, deck: usize) {
    let (playing, queued) = deck_state(app, deck);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), WAVE_HEIGHT), Sense::hover());
    ui.painter().rect_filled(rect, 8.0, theme::WELL);
    let note = |ui: &egui::Ui, text: &str| {
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            text,
            FontId::proportional(12.0),
            theme::TEXT_DIM,
        );
    };
    // A stopped deck shows the pattern on its first pad, as a loaded track.
    let first_pad = app.project.live.decks[deck]
        .pads
        .iter()
        .flatten()
        .next()
        .copied();
    let Some(pattern) = playing.or(queued).or(first_pad) else {
        note(ui, "Right-click a pad to put a pattern on it");
        return;
    };
    let Some(peaks) = app.waveform(pattern) else {
        note(ui, "Drawing waveform…");
        return;
    };
    let Some(info) = app.project.patterns.get(pattern) else {
        return;
    };
    // The playhead, as a share of the pattern; none while only queued.
    let done = playing.map(|_| {
        let length = info.ticks().max(1);
        let tick = app.shared.tick.load(Ordering::Relaxed);
        let into = tick.saturating_sub(app.shared.live.started(deck));
        (into % length) as f32 / length as f32
    });
    let colour = DECK_COLOURS[deck];
    let painter = ui.painter_at(rect);
    let loudest = peaks.iter().fold(0.0f32, |m, &p| m.max(p)).max(1e-4);
    let inner = rect.shrink2(vec2(4.0, 6.0));
    let step = inner.width() / peaks.len() as f32;
    for (column, &peak) in peaks.iter().enumerate() {
        let x = inner.left() + (column as f32 + 0.5) * step;
        let half = ((peak / loudest) * inner.height() / 2.0).max(0.5);
        let shade = match done {
            Some(done) if (column as f32) < done * peaks.len() as f32 => 1.0,
            Some(_) => 0.55,
            None => 0.3,
        };
        painter.vline(
            x,
            (inner.center().y - half)..=(inner.center().y + half),
            theme::stroke(step.max(1.0), colour.gamma_multiply(shade)),
        );
    }
    for bar in 1..info.bars {
        let x = inner.left() + inner.width() * bar as f32 / info.bars as f32;
        painter.vline(x, rect.y_range(), theme::stroke(1.0, theme::PANEL));
    }
    if let Some(done) = done {
        let x = inner.left() + inner.width() * done;
        painter.vline(x, rect.y_range(), theme::stroke(2.0, Color32::WHITE));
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
                    one_shot: app.project.live.decks[deck].one_shot[pad],
                };
                let response = pad_button(app, ui, vec2(width, PAD_HEIGHT), pad, &look);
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
    one_shot: bool,
}

fn pad_button(
    app: &FaderApp,
    ui: &mut egui::Ui,
    size: egui::Vec2,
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
    let colour = widgets::palette_colour(pattern_place(app, pattern));
    if look.playing {
        // Lit: bright at the top, glowing in its own colour.
        gauges::glow(painter, rect, PAD_ROUNDING, colour, 22.0);
        let top = gauges::blend(Color32::WHITE, colour, 0.35);
        gauges::fade_rect(painter, rect, PAD_ROUNDING, top, colour);
    } else {
        // Waiting: the colour fades from the top down into the panel.
        let top = gauges::blend(colour, theme::PANEL, IDLE_TOP);
        let bottom = gauges::blend(colour, theme::PANEL, IDLE_SHADE);
        gauges::fade_rect(painter, rect, PAD_ROUNDING, top, bottom);
        painter.rect_stroke(
            rect,
            PAD_ROUNDING,
            theme::stroke(1.0, gauges::blend(colour, theme::PANEL, 0.45)),
        );
    }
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
    if look.one_shot {
        painter.text(
            rect.right_top() + vec2(-10.0, 8.0),
            Align2::RIGHT_TOP,
            "ONCE",
            FontId::proportional(12.0),
            text,
        );
        return response.on_hover_text("Plays once, then back to the loop");
    }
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
        let mut once = app.project.live.decks[deck].one_shot[pad];
        if ui
            .checkbox(&mut once, "Play once, then back to the loop")
            .on_hover_text("Or hold Shift and press the pad on the FLkey")
            .clicked()
        {
            actions.push(Action::ToggleOnce { deck, pad });
            ui.close_menu();
        }
        if let Some(channel) = edit_audio_menu(&app.project, ui, pattern) {
            actions.push(Action::EditAudio { pattern, channel });
        }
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
    let first_knob = deck * DeckKnob::ALL.len() + 1;
    ui.columns(DeckKnob::ALL.len(), |columns| {
        for (index, (knob, ui)) in DeckKnob::ALL.into_iter().zip(columns).enumerate() {
            ui.vertical_centered(|ui| {
                let label = format!("K{}", first_knob + index);
                ui.label(RichText::new(label).color(theme::TEXT_DIM).small());
                let mut value = deck_knob(app, deck, knob);
                let (default, centred) = match knob {
                    DeckKnob::Filter => (0.5, true),
                    DeckKnob::Volume => (1.0, false),
                    DeckKnob::Delay | DeckKnob::Reverb => (0.0, false),
                };
                let turned = gauges::ring_knob(
                    ui,
                    &mut value,
                    0.0..=1.0,
                    default,
                    centred,
                    DECK_COLOURS[deck],
                    KNOB_DIAMETER,
                )
                .on_hover_text("Drag up and down · double-click to reset");
                if turned.changed() {
                    set_deck_knob(app, deck, knob, value);
                }
                ui.label(RichText::new(knob.label()).strong());
                let reading = knob_reading(knob, value);
                ui.label(RichText::new(reading).color(theme::TEXT_DIM).small());
            });
        }
    });
}

/// What a deck knob is set to, in words: "LP 40%", "32%", "-3.1 dB".
fn knob_reading(knob: DeckKnob, value: f32) -> String {
    match knob {
        DeckKnob::Filter if (value - 0.5).abs() < 0.01 => "off".to_string(),
        DeckKnob::Filter if value < 0.5 => format!("LP {:.0}%", (0.5 - value) * 200.0),
        DeckKnob::Filter => format!("HP {:.0}%", (value - 0.5) * 200.0),
        DeckKnob::Delay | DeckKnob::Reverb => format!("{:.0}%", value * 100.0),
        DeckKnob::Volume if value <= 0.001 => "-inf dB".to_string(),
        DeckKnob::Volume => format!("{:.1} dB", 20.0 * value.log10()),
    }
}

/// Every pattern, for putting on pads. Press Record on the FLkey (or Load
/// here), choose with the channel rack buttons or a click, then press a pad
/// to put the highlighted pattern on it.
fn pattern_list(app: &mut FaderApp, ui: &mut egui::Ui) {
    let count = app.project.patterns.len();
    app.view.live_browse = app.view.live_browse.min(count.saturating_sub(1));
    ui.horizontal(|ui| {
        ui.label(RichText::new("PATTERNS").strong().color(theme::TEXT_DIM));
        let loading = app.view.browsing;
        let label = RichText::new(if loading { "Loading…" } else { "Load" }).strong();
        if ui
            .selectable_label(loading, label)
            .on_hover_text("Or press Record on the FLkey")
            .clicked()
        {
            live_control::toggle_loading(app);
        }
        let (hint, colour) = if loading {
            (
                "Choose a pattern (channel rack buttons or click), then press a pad to load it",
                theme::ACCENT,
            )
        } else {
            (
                "Channel rack buttons choose a pattern · press Record, then a pad, to load it",
                theme::TEXT_DIM,
            )
        };
        ui.label(RichText::new(hint).color(colour).small());
    });
    egui::ScrollArea::vertical()
        .id_salt("live_patterns")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for pattern in 0..count {
                let row = pattern_row(app, ui, pattern);
                if row.clicked() {
                    app.view.live_browse = pattern;
                }
                row.context_menu(|ui| {
                    if let Some(channel) = edit_audio_menu(&app.project, ui, pattern) {
                        app.edit_pattern_audio(pattern, channel);
                    }
                });
            }
        });
}

fn pattern_row(app: &mut FaderApp, ui: &mut egui::Ui, pattern: usize) -> egui::Response {
    let highlighted = app.view.live_browse == pattern;
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), LIST_ROW), Sense::click());
    if highlighted && app.view.live_browse_moved {
        response.scroll_to_me(None);
        app.view.live_browse_moved = false;
    }
    let fill = if highlighted {
        theme::ACCENT.gamma_multiply(if app.view.browsing { 0.35 } else { 0.18 })
    } else if response.hovered() {
        theme::ROW_LIGHT
    } else {
        theme::PANEL
    };
    ui.painter()
        .rect_filled(rect.shrink2(vec2(0.0, 1.0)), 6.0, fill);
    let colour = widgets::palette_colour(pattern_place(app, pattern));
    let chip = Rect::from_min_size(rect.left_top() + vec2(8.0, 8.0), vec2(6.0, LIST_ROW - 16.0));
    ui.painter().rect_filled(chip, 2.0, colour);
    let (name, bars) = app
        .project
        .patterns
        .get(pattern)
        .map_or((String::new(), 0), |p| (p.name.clone(), p.bars));
    let text = |x: f32, text: String, colour: Color32| {
        ui.painter().text(
            egui::pos2(rect.left() + x, rect.center().y),
            Align2::LEFT_CENTER,
            text,
            FontId::proportional(13.0),
            colour,
        );
    };
    text(22.0, format!("{}", pattern + 1), theme::TEXT_DIM);
    text(48.0, name, theme::TEXT);
    let plural = if bars == 1 { "" } else { "s" };
    text(260.0, format!("{bars} bar{plural}"), theme::TEXT_DIM);
    text(340.0, pads_holding(app, pattern), theme::ACCENT);
    let wave = Rect::from_min_max(
        egui::pos2(rect.left() + 440.0, rect.top() + 6.0),
        egui::pos2(rect.right() - 8.0, rect.bottom() - 6.0),
    );
    if wave.width() > 40.0 {
        if let Some(peaks) = app.waveform(pattern) {
            mini_wave(ui, wave, &peaks, colour);
        }
    }
    response
}

/// Which pads hold a pattern, such as "A1 B3".
fn pads_holding(app: &FaderApp, pattern: usize) -> String {
    let mut found = Vec::new();
    for (deck, set_deck) in app.project.live.decks.iter().enumerate() {
        for (slot, held) in set_deck.pads.iter().enumerate() {
            if *held == Some(pattern) {
                found.push(format!("{}{}", DECK_NAMES[deck], slot + 1));
            }
        }
    }
    found.join(" ")
}

fn mini_wave(ui: &egui::Ui, rect: Rect, peaks: &[f32], colour: Color32) {
    let painter = ui.painter_at(rect);
    let loudest = peaks.iter().fold(0.0f32, |m, &p| m.max(p)).max(1e-4);
    let step = rect.width() / peaks.len().max(1) as f32;
    for (column, &peak) in peaks.iter().enumerate() {
        let x = rect.left() + (column as f32 + 0.5) * step;
        let half = ((peak / loudest) * rect.height() / 2.0).max(0.5);
        painter.vline(
            x,
            (rect.center().y - half)..=(rect.center().y + half),
            theme::stroke(step.max(1.0), colour.gamma_multiply(0.6)),
        );
    }
}

/// The two decks' volumes as LED ladders lit by their levels, and the
/// crossfader between them.
fn middle(app: &mut FaderApp, ui: &mut egui::Ui) {
    egui::Frame::group(ui.style())
        .fill(theme::PANEL)
        .rounding(10.0)
        .inner_margin(12.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("MIXER").color(theme::TEXT_DIM).small());
                ui.add_space(14.0);
                // Each deck gets an equal half of the mixer, its fader centred
                // in it, so A and B sit evenly about the middle.
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    let half = ui.available_width() / DECK_COUNT as f32;
                    let column = egui::Layout::top_down(egui::Align::Center);
                    for deck in 0..DECK_COUNT {
                        ui.allocate_ui_with_layout(vec2(half, DECK_FADER.y), column, |ui| {
                            ui.set_width(half);
                            let mut volume = app.project.live.decks[deck].volume;
                            let level = app.deck_peaks[deck];
                            // Grey while the deck is stopped; the colour of
                            // its pattern while it plays, as on its pads.
                            let colour = deck_state(app, deck).0.map_or(gauges::UNUSED, |p| {
                                widgets::palette_colour(pattern_place(app, p))
                            });
                            let moved = gauges::ladder_fader(
                                ui,
                                &mut volume,
                                0.0..=1.0,
                                1.0,
                                1.0,
                                level,
                                colour,
                                DECK_FADER,
                            )
                            .on_hover_text("Deck volume · also knob K4 / K8");
                            if moved.changed() {
                                set_deck_knob(app, deck, DeckKnob::Volume, volume);
                            }
                            ui.label(
                                RichText::new(DECK_NAMES[deck])
                                    .strong()
                                    .color(DECK_COLOURS[deck]),
                            );
                        });
                    }
                });
                ui.add_space(16.0);
                crossfader(app, ui);
            });
        });
}

fn crossfader(app: &mut FaderApp, ui: &mut egui::Ui) {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, 30.0), Sense::click_and_drag());
    if let Some(pointer) = response.interact_pointer_pos() {
        app.project.live.crossfade = ((pointer.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
    }
    if response.double_clicked() {
        app.project.live.crossfade = 0.5;
    }
    let painter = ui.painter();
    let groove = Rect::from_center_size(rect.center(), vec2(width, 10.0));
    let dark = Color32::from_rgb(0x2a, 0x2d, 0x35);
    gauges::fade_across(painter, groove, DECK_COLOURS[0], dark, DECK_COLOURS[1]);
    let x = rect.left() + rect.width() * app.project.live.crossfade;
    let handle = Rect::from_center_size(egui::pos2(x, rect.center().y), vec2(16.0, 28.0));
    gauges::glow(painter, handle, 4.0, Color32::BLACK, 10.0);
    painter.rect_filled(handle, 4.0, Color32::WHITE);
    painter.vline(
        x,
        (handle.top() + 6.0)..=(handle.bottom() - 6.0),
        theme::stroke(2.0, theme::PANEL),
    );
    ui.horizontal(|ui| {
        ui.label(RichText::new("A").color(DECK_COLOURS[0]).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new("B").color(DECK_COLOURS[1]).strong());
        });
    });
    let hint = "Crossfader · FLkey mod strip · double-click to centre";
    ui.label(RichText::new(hint).color(theme::TEXT_DIM).small());
}
