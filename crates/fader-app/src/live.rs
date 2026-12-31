//! The Live workspace: two decks, as on a DJ controller. Each deck is a
//! mixer insert with eight pads holding patterns; a pad plays its pattern on
//! the deck's channels from the next launch line, and a crossfader blends
//! the decks. The decks lie one over the other on the same bars, so that
//! they can be compared, with their pads side by side under them as on the
//! FLkey: the left half of its pads is deck A and the right half deck B,
//! knobs 1 to 4 and 5 to 8 are each deck's filter, delay, reverb and volume,
//! and the modulation strip is the crossfader.

use crate::app::{edit_audio_menu, FaderApp};
use crate::live_control::{self, deck_knob, deck_state, pattern_place, set_deck_knob, DeckKnob};
use crate::workspace::Workspace;
use crate::{gauges, theme, widgets};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Rect, RichText, Sense, UiBuilder};
use fader_core::live_set::{LaunchGrid, DECK_COUNT, DECK_PADS};
use fader_core::{PPQ, TICKS_PER_BAR};
use fader_engine::Command;
use std::sync::atomic::Ordering;

const DECK_NAMES: [&str; DECK_COUNT] = ["A", "B"];
const PADS_PER_ROW: usize = 4;
const PAD_GAP: f32 = 6.0;
const PAD_HEIGHT: std::ops::RangeInclusive<f32> = 56.0..=130.0;
/// How often a pattern waiting for the launch line flashes.
const BLINKS_PER_SECOND: f64 = 3.0;
const HEADER_HEIGHT: f32 = 34.0;
const FADER_HEIGHT: f32 = 44.0;
const KNOBS_HEIGHT: f32 = 92.0;
const KNOB_DIAMETER: f32 = 44.0;
const BETWEEN_DECKS: f32 = 24.0;
const LIST_ROW: f32 = 34.0;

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
    live_control::fill_empty_decks(app);
    let mut actions = Vec::new();
    if app.view.browsing {
        let frame = egui::Frame::none().fill(theme::SURFACE).inner_margin(10.0);
        egui::SidePanel::left("live_patterns")
            .default_width(300.0)
            .width_range(220.0..=520.0)
            .frame(frame)
            .show(ctx, |ui| pattern_list(app, ui));
    }
    let frame = egui::Frame::none().fill(theme::PANEL).inner_margin(12.0);
    egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
        top_bar(app, ui, &mut actions);
        ui.add_space(6.0);
        let area = ui.available_rect_before_wrap();
        let pad = (area.height() * 0.13).clamp(*PAD_HEIGHT.start(), *PAD_HEIGHT.end());
        let pads_height = 2.0 * pad + PAD_GAP + 10.0 + KNOBS_HEIGHT;
        let decks = area.with_max_y(area.bottom() - pads_height - 12.0);
        let deck_height = (decks.height() - FADER_HEIGHT) / 2.0;
        let bars = longest(app);
        for deck in 0..DECK_COUNT {
            let top = decks.top() + deck as f32 * (deck_height + FADER_HEIGHT);
            let rect = Rect::from_min_size(pos2(area.left(), top), vec2(area.width(), deck_height));
            let header = rect.with_max_y(top + HEADER_HEIGHT);
            ui.allocate_new_ui(UiBuilder::new().max_rect(header), |ui| {
                deck_header(app, ui, deck, &mut actions)
            });
            waveform(app, ui, rect.with_min_y(header.bottom()), deck, bars);
        }
        let between = Rect::from_min_size(
            pos2(area.left(), decks.top() + deck_height),
            vec2(area.width(), FADER_HEIGHT),
        );
        crossfader(app, ui, between);
        let half = (area.width() - BETWEEN_DECKS) / 2.0;
        for deck in 0..DECK_COUNT {
            let left = area.left() + deck as f32 * (half + BETWEEN_DECKS);
            let top = area.bottom() - pads_height;
            let rect = Rect::from_min_size(pos2(left, top), vec2(half, pads_height));
            ui.allocate_new_ui(UiBuilder::new().max_rect(rect), |ui| {
                pads(app, ui, deck, pad, &mut actions);
                ui.add_space(10.0);
                knobs(app, ui, deck);
            });
        }
    });
    for action in actions {
        apply(app, action);
    }
    if app.is_playing() {
        // Keeps the playheads moving and waiting pads flashing.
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
            app.go(Workspace::Write);
        }
        Action::EditAudio { pattern, channel } => app.edit_pattern_audio(pattern, channel),
        Action::ToggleOnce { deck, pad } => live_control::toggle_one_shot(app, deck, pad),
        Action::StopDeck(deck) => live_control::stop_deck(app, deck),
        Action::StopAll => app.send(Command::StopClips),
    }
}

fn top_bar(app: &mut FaderApp, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Launch on").color(theme::TEXT_DIM));
        ui.spacing_mut().item_spacing.x = 2.0;
        for grid in LaunchGrid::ALL {
            let chosen = app.project.live.grid == grid;
            if widgets::pick(ui, chosen, grid.label())
                .on_hover_text("A pad you press waits for the next one of these")
                .clicked()
            {
                app.project.live.grid = grid;
            }
        }
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Stop both decks").clicked() {
                actions.push(Action::StopAll);
            }
            if widgets::pick(ui, app.view.browsing, "Load pads")
                .on_hover_text("Choose a pattern, then press the pad to put it on. Record on the FLkey does the same")
                .clicked()
            {
                live_control::toggle_loading(app);
            }
        });
    });
}

/// What a deck shows: what it plays, what waits, or while stopped the
/// pattern on its first pad, as a loaded track.
fn on_show(app: &FaderApp, deck: usize) -> Option<usize> {
    let (playing, queued) = deck_state(app, deck);
    let first = || {
        app.project.live.decks[deck]
            .pads
            .iter()
            .flatten()
            .next()
            .copied()
    };
    playing.or(queued).or_else(first)
}

/// The bars both waveforms are drawn over: those of the longer pattern.
fn longest(app: &FaderApp) -> u32 {
    (0..DECK_COUNT)
        .filter_map(|deck| app.project.patterns.get(on_show(app, deck)?))
        .map(|pattern| pattern.bars)
        .max()
        .unwrap_or(1)
        .max(1)
}

/// How many ticks into its pattern a playing deck is.
fn into_pattern(app: &FaderApp, deck: usize, pattern: usize) -> u32 {
    let tick = app.shared.tick.load(Ordering::Relaxed);
    let length = app.project.pattern_ticks(pattern).max(1);
    tick.saturating_sub(app.shared.live.started(deck)) % length
}

/// Whole beats until the next launch line.
fn beats_to_launch(tick: u32, grid: u32) -> u32 {
    let grid = grid.max(1);
    (grid - tick % grid).div_ceil(PPQ)
}

/// The deck's letter, what it plays, how far in, and what comes next.
fn deck_header(app: &mut FaderApp, ui: &mut egui::Ui, deck: usize, actions: &mut Vec<Action>) {
    let (playing, queued) = deck_state(app, deck);
    let name = |pattern: usize| {
        app.project
            .patterns
            .get(pattern)
            .map_or("?", |p| p.name.as_str())
    };
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let title = |text: &str| RichText::new(text).size(theme::TITLE);
        ui.label(title(DECK_NAMES[deck]).color(theme::TEXT_DIM));
        match playing {
            Some(pattern) => {
                ui.label(title(name(pattern)));
                let into = into_pattern(app, deck, pattern);
                let bars = app.project.patterns.get(pattern).map_or(1, |p| p.bars);
                let place = format!(
                    "bar {}.{} of {bars}",
                    into / TICKS_PER_BAR + 1,
                    into % TICKS_PER_BAR / PPQ + 1
                );
                // As wide as it gets, so that what comes next stays put.
                let (rect, _) = ui.allocate_exact_size(vec2(84.0, 20.0), Sense::hover());
                ui.painter().text(
                    rect.left_center(),
                    Align2::LEFT_CENTER,
                    place,
                    theme::font(theme::LARGE),
                    theme::TEXT_DIM,
                );
            }
            None => {
                ui.label(title("Stopped").color(theme::TEXT_DIM));
            }
        }
        if let Some(next) = queued {
            let tick = app.shared.tick.load(Ordering::Relaxed);
            let beats = beats_to_launch(tick, app.project.live.grid.ticks());
            ui.label(title(&format!("Next: {}", name(next))));
            if app.is_playing() {
                let beat = if beats == 1 { "beat" } else { "beats" };
                let text = RichText::new(format!("in {beats} {beat}"));
                ui.label(text.size(theme::LARGE).color(theme::TEXT_DIM));
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let stop = format!("Stop {}", DECK_NAMES[deck]);
            if ui
                .add_enabled(playing.is_some(), egui::Button::new(stop))
                .on_hover_text("Stops this deck at the next launch line")
                .clicked()
            {
                actions.push(Action::StopDeck(deck));
            }
            gauges::level_bar(ui, app.deck_peaks[deck], vec2(120.0, 6.0));
        });
    });
}

/// The deck's pattern as a waveform over `bars` bars, with the playhead.
/// While stopped it shows, dimmed, what would play.
fn waveform(app: &mut FaderApp, ui: &mut egui::Ui, rect: Rect, deck: usize, bars: u32) {
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, theme::ROUNDING, theme::WELL);
    let note = |text: &str| {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            text,
            theme::font(theme::BODY),
            theme::TEXT_DIM,
        );
    };
    let Some(pattern) = on_show(app, deck) else {
        note("Right-click a pad to put a pattern on it");
        return;
    };
    let Some(peaks) = app.waveform(pattern) else {
        note("Drawing waveform…");
        return;
    };
    let playing = deck_state(app, deck).0;
    let ticks = app.project.pattern_ticks(pattern).max(1);
    let done = playing.map(|_| into_pattern(app, deck, pattern) as f32 / ticks as f32);
    let bar_width = rect.width() / bars as f32;
    let length = ticks as f32 / TICKS_PER_BAR as f32;
    let own = rect.with_max_x(rect.left() + length * bar_width);
    let colour = |along: f32| match done {
        Some(done) if along < done => theme::TEXT,
        Some(_) => gauges::blend(theme::TEXT, theme::WELL, 0.5),
        None => gauges::blend(theme::TEXT, theme::WELL, 0.25),
    };
    let inner = own.shrink2(vec2(0.0, 6.0));
    gauges::wave(&painter, inner, &peaks, gauges::loudest(&peaks), colour);
    for bar in 0..bars {
        let x = rect.left() + bar as f32 * bar_width;
        painter.vline(x, rect.y_range(), theme::stroke(1.0, theme::EDGE));
        painter.text(
            pos2(x + 5.0, rect.top() + 3.0),
            Align2::LEFT_TOP,
            (bar + 1).to_string(),
            theme::font(theme::SMALL),
            theme::TEXT_DIM,
        );
    }
    if let Some(done) = done {
        let x = own.left() + own.width() * done;
        painter.vline(x, rect.y_range(), theme::stroke(3.0, theme::SIGNAL));
    }
}

fn pads(app: &FaderApp, ui: &mut egui::Ui, deck: usize, height: f32, actions: &mut Vec<Action>) {
    let blink = (ui.input(|i| i.time) * BLINKS_PER_SECOND) as i64 % 2 == 0;
    let (playing, queued) = deck_state(app, deck);
    let width = (ui.available_width() - PAD_GAP * (PADS_PER_ROW - 1) as f32) / PADS_PER_ROW as f32;
    ui.spacing_mut().item_spacing.y = PAD_GAP;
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
                let response = pad_button(app, ui, vec2(width, height), pad, &look);
                if response.clicked() {
                    actions.push(Action::Press { deck, pad });
                }
                response.context_menu(|ui| pad_menu(app, ui, deck, pad, pattern, actions));
            }
        });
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
    let painter = ui.painter_at(rect);
    let Some(pattern) = look.pattern else {
        painter.rect_filled(rect, theme::ROUNDING, theme::WELL);
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "+",
            theme::font(theme::LARGE),
            theme::TEXT_DIM,
        );
        return response.on_hover_text("Right-click to put a pattern on this pad");
    };
    let (fill, text) = if look.playing {
        (theme::SIGNAL, theme::TEXT_ON)
    } else if response.hovered() {
        (theme::EDGE, theme::TEXT)
    } else {
        (theme::RAISED, theme::TEXT)
    };
    painter.rect_filled(rect, theme::ROUNDING, fill);
    if look.queued {
        let edge = theme::stroke(3.0, theme::TEXT);
        painter.rect_stroke(rect.shrink(1.5), theme::ROUNDING, edge);
    }
    let name = app
        .project
        .patterns
        .get(pattern)
        .map_or("?", |p| p.name.as_str());
    painter.text(
        rect.left_bottom() + vec2(12.0, -9.0),
        Align2::LEFT_BOTTOM,
        name,
        theme::font(theme::TITLE),
        text,
    );
    let small = theme::font(theme::SMALL);
    painter.text(
        rect.left_top() + vec2(12.0, 8.0),
        Align2::LEFT_TOP,
        (pad + 1).to_string(),
        small.clone(),
        text,
    );
    let mark = Rect::from_min_size(rect.right_top() + vec2(-24.0, 11.0), vec2(12.0, 6.0));
    let colour = widgets::palette_colour(pattern_place(app, pattern));
    painter.rect_filled(mark, 0.0, colour);
    if look.one_shot {
        painter.text(
            mark.left_center() - vec2(6.0, 0.0),
            Align2::RIGHT_CENTER,
            "once",
            small,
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
        if widgets::pick(ui, current == Some(index), pattern.name.as_str()).clicked() {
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
        if ui.button("Edit in Write").clicked() {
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
    ui.spacing_mut().item_spacing.y = 2.0;
    ui.columns(DeckKnob::ALL.len(), |columns| {
        for (index, (knob, ui)) in DeckKnob::ALL.into_iter().zip(columns).enumerate() {
            ui.vertical_centered(|ui| {
                let mut value = deck_knob(app, deck, knob);
                let (default, centred) = match knob {
                    DeckKnob::Filter => (0.5, true),
                    DeckKnob::Volume => (1.0, false),
                    DeckKnob::Delay | DeckKnob::Reverb => (0.0, false),
                };
                let tip = format!(
                    "Knob {} on the FLkey. Drag up and down, double-click to reset",
                    first_knob + index
                );
                let turned = gauges::ring_knob(
                    ui,
                    &mut value,
                    0.0..=1.0,
                    default,
                    centred,
                    theme::TEXT,
                    KNOB_DIAMETER,
                )
                .on_hover_text(tip);
                if turned.changed() {
                    set_deck_knob(app, deck, knob, value);
                }
                ui.label(knob.label());
                ui.label(RichText::new(knob_reading(knob, value)).color(theme::TEXT_DIM));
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
        DeckKnob::Volume if value <= 0.001 => "off".to_string(),
        DeckKnob::Volume => format!("{:.1} dB", 20.0 * value.log10()),
    }
}

/// Every pattern, to put on pads: choose one with the channel rack buttons
/// or a click, then press the pad to put it on.
fn pattern_list(app: &mut FaderApp, ui: &mut egui::Ui) {
    let count = app.project.patterns.len();
    app.view.live_browse = app.view.live_browse.min(count.saturating_sub(1));
    ui.label(RichText::new("Load pads").size(theme::LARGE));
    ui.label(RichText::new("Choose a pattern, then press a pad.").color(theme::TEXT_DIM));
    ui.add_space(6.0);
    egui::ScrollArea::vertical()
        .id_salt("live_patterns")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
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
    let painter = ui.painter_at(rect);
    if highlighted || response.hovered() {
        painter.rect_filled(rect, theme::ROUNDING, theme::RAISED);
    }
    if highlighted {
        painter.rect_filled(rect.with_max_x(rect.left() + 2.0), 0.0, theme::ACCENT);
    }
    let mark = Rect::from_center_size(rect.left_center() + vec2(14.0, 0.0), vec2(8.0, 8.0));
    let colour = widgets::palette_colour(pattern_place(app, pattern));
    painter.rect_filled(mark, 0.0, colour);
    let (name, bars) = app
        .project
        .patterns
        .get(pattern)
        .map_or((String::new(), 0), |p| (p.name.clone(), p.bars));
    let text = |at, align, text: String, colour: Color32| {
        painter.text(at, align, text, theme::font(theme::BODY), colour)
    };
    text(
        rect.left_center() + vec2(26.0, 0.0),
        Align2::LEFT_CENTER,
        name,
        theme::TEXT,
    );
    let held = pads_holding(app, pattern);
    let right = if held.is_empty() {
        widgets::bars(bars)
    } else {
        format!("{held}   {}", widgets::bars(bars))
    };
    text(
        rect.right_center() - vec2(6.0, 0.0),
        Align2::RIGHT_CENTER,
        right,
        theme::TEXT_DIM,
    );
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

fn crossfader(app: &mut FaderApp, ui: &mut egui::Ui, area: Rect) {
    let width = (area.width() * 0.5).clamp(260.0, 640.0);
    let rect = Rect::from_center_size(area.center(), vec2(width, 28.0));
    let id = ui.id().with("crossfader");
    let response = ui
        .interact(rect, id, Sense::click_and_drag())
        .on_hover_text("Crossfader: the FLkey's mod strip moves it too. Double-click to centre");
    if let Some(pointer) = response.interact_pointer_pos() {
        app.project.live.crossfade = ((pointer.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
    }
    if response.double_clicked() {
        app.project.live.crossfade = 0.5;
    }
    let painter = ui.painter();
    let groove = Rect::from_center_size(rect.center(), vec2(width, 6.0));
    painter.rect_filled(groove, theme::ROUNDING, theme::WELL);
    painter.vline(
        rect.center().x,
        groove.y_range().expand(5.0),
        theme::stroke(1.0, theme::EDGE),
    );
    let x = rect.left() + rect.width() * app.project.live.crossfade;
    let handle = Rect::from_center_size(pos2(x, rect.center().y), vec2(20.0, 26.0));
    painter.rect_filled(handle, theme::ROUNDING, theme::TEXT);
    painter.vline(
        x,
        handle.shrink(5.0).y_range(),
        theme::stroke(2.0, theme::PANEL),
    );
    for (name, at, align) in [
        (
            "A",
            rect.left_center() - vec2(14.0, 0.0),
            Align2::RIGHT_CENTER,
        ),
        (
            "B",
            rect.right_center() + vec2(14.0, 0.0),
            Align2::LEFT_CENTER,
        ),
    ] {
        let font = theme::font(theme::LARGE);
        painter.text(at, align, name, font, theme::TEXT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wait_for_a_launch_counts_down_in_whole_beats() {
        assert_eq!(beats_to_launch(0, TICKS_PER_BAR), 4);
        assert_eq!(beats_to_launch(1, TICKS_PER_BAR), 4);
        assert_eq!(beats_to_launch(PPQ, TICKS_PER_BAR), 3);
        assert_eq!(beats_to_launch(TICKS_PER_BAR - 1, TICKS_PER_BAR), 1);
        assert_eq!(beats_to_launch(PPQ * 5, PPQ), 1);
    }
}
