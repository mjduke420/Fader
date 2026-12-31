//! The channel rack: one row per instrument, its controls on the left and
//! its steps on the same ruler as the piano roll below. A channel with a
//! melody shows its notes instead, as steps could not.

use crate::app::FaderApp;
use crate::write::{Timeline, GUTTER};
use crate::{theme, widgets};
use eframe::egui::{self, pos2, vec2, Rect, Sense, UiBuilder};
use fader_core::groove::{Ramp, ROLLS};
use fader_core::{AutoTarget, Instrument, Note, Project, ROOT_NOTE, TICKS_PER_STEP};
use std::path::PathBuf;
use std::sync::atomic::Ordering;

const ROW_HEIGHT: f32 = 28.0;
const STEP_HEIGHT: f32 = 22.0;
const NAME_WIDTH: f32 = 126.0;
const SWATCH: egui::Vec2 = vec2(10.0, 22.0);
const PALETTE_SWATCH: f32 = 18.0;

/// How tall the rack is with all of its channels in sight.
pub fn height(channels: usize) -> f32 {
    channels as f32 * ROW_HEIGHT + 4.0
}

enum RowAction {
    Delete(usize),
    Clone(usize),
}

/// The channel rack. A sample dropped anywhere on it becomes a new channel.
pub fn panel(app: &mut FaderApp, ui: &mut egui::Ui, area: Rect, time: Timeline) {
    // The step under the playhead, to mark while the pattern plays.
    let playing_step = (app.is_playing() && app.view.pattern_mode())
        .then(|| app.shared.tick.load(Ordering::Relaxed) / TICKS_PER_STEP);
    let mut action = None;
    ui.set_clip_rect(area.intersect(ui.clip_rect()));
    egui::ScrollArea::vertical()
        .id_salt("rack")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for index in 0..app.project.channels.len() {
                let size = vec2(area.width(), ROW_HEIGHT);
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                if ui.is_rect_visible(rect) {
                    row(app, ui, rect, index, time, playing_step, &mut action);
                }
            }
            if app.project.channels.is_empty() {
                ui.label(
                    "No channels yet. Double-click a sound on the left, or press Add channel.",
                );
            }
        });
    match action {
        Some(RowAction::Delete(index)) => app.project.remove_channel(index),
        Some(RowAction::Clone(index)) => {
            if let Some(copy) = app.project.clone_channel(index) {
                app.view.selected = copy;
            }
        }
        None => {}
    }
    accept_dropped_sample(app, ui.ctx(), area);
}

/// A sample dragged from the browser and let go over the rack becomes a new
/// channel. The rack is outlined while a sample is held over it.
fn accept_dropped_sample(app: &mut FaderApp, ctx: &egui::Context, rack: egui::Rect) {
    if !egui::DragAndDrop::has_payload_of_type::<PathBuf>(ctx) {
        return;
    }
    let (pointer, released) = ctx.input(|i| (i.pointer.interact_pos(), i.pointer.any_released()));
    if !pointer.is_some_and(|p| rack.contains(p)) {
        return;
    }
    ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::new("rack_drop"),
    ))
    .rect_stroke(
        rack,
        crate::theme::ROUNDING,
        theme::stroke(2.0, theme::ACCENT),
    );
    if released {
        if let Some(path) = egui::DragAndDrop::take_payload::<PathBuf>(ctx) {
            app.add_sampler_channel(&path);
        }
    }
}

fn row(
    app: &mut FaderApp,
    ui: &mut egui::Ui,
    rect: Rect,
    index: usize,
    time: Timeline,
    playing_step: Option<u32>,
    action: &mut Option<RowAction>,
) {
    let selected = app.view.selected == index;
    let gutter = Rect::from_min_size(rect.min, vec2(GUTTER - 6.0, ROW_HEIGHT));
    if selected {
        let painter = ui.painter();
        painter.rect_filled(gutter, theme::ROUNDING, theme::RAISED);
        painter.rect_filled(gutter.with_max_x(gutter.left() + 2.0), 0.0, theme::ACCENT);
    }
    let inside = UiBuilder::new()
        .max_rect(gutter.with_min_x(gutter.left() + 7.0))
        .layout(egui::Layout::left_to_right(egui::Align::Center));
    ui.allocate_new_ui(inside, |ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        ui.push_id(index, |ui| {
            ui.horizontal_centered(|ui| controls(app, ui, index, action));
        });
    });
    let across = rect.with_min_x(time.left).with_max_x(time.right);
    let clip = ui.clip_rect();
    ui.set_clip_rect(clip.intersect(across));
    let melody = melody(&app.project, app.view.pattern, index);
    if melody {
        notes(app, ui, across, index, time);
    } else {
        steps(app, ui, across, index, time, playing_step);
    }
    ui.set_clip_rect(clip);
}

/// Whether steps cannot show what a channel plays in a pattern: notes of
/// other pitches, or held ones. A one-shot drum always gets its steps.
fn melody(project: &Project, pattern: usize, channel: usize) -> bool {
    let one_shot = matches!(
        project.channels.get(channel).map(|c| &c.instrument),
        Some(Instrument::Sampler(sampler)) if sampler.one_shot
    );
    let tune = |note: &Note| note.pitch != ROOT_NOTE || note.len > TICKS_PER_STEP;
    let notes = project.patterns.get(pattern).map(|p| p.notes(channel));
    !one_shot && notes.is_some_and(|notes| notes.iter().any(tune))
}

/// The channel's notes, small; the piano roll below is where to edit them.
fn notes(app: &mut FaderApp, ui: &egui::Ui, across: Rect, channel: usize, time: Timeline) {
    let rect = across.shrink2(vec2(0.0, (ROW_HEIGHT - STEP_HEIGHT) / 2.0));
    let end = time.x(time.steps() * TICKS_PER_STEP);
    let id = ui.id().with(("notes", channel));
    let response = ui
        .interact(rect.with_max_x(rect.right().min(end)), id, Sense::click())
        .on_hover_text("Its notes. Click to edit them in the piano roll");
    if response.clicked() {
        app.view.selected = channel;
    }
    let painter = ui.painter();
    let back = Rect::from_min_max(pos2(time.x(0), rect.top()), pos2(end, rect.bottom()));
    painter.rect_filled(back.shrink2(vec2(1.0, 0.0)), theme::ROUNDING, theme::WELL);
    let Some(pattern) = app.project.patterns.get(app.view.pattern) else {
        return;
    };
    let notes = pattern.notes(channel);
    let (low, high) = notes.iter().fold((127, 0), |(low, high), n| {
        (n.pitch.min(low), n.pitch.max(high))
    });
    let span = f32::from(high.max(low) - low).max(1.0);
    let colour = widgets::channel_colour(&app.project, channel);
    for note in notes {
        let up = if high == low {
            0.5
        } else {
            f32::from(note.pitch - low) / span
        };
        let y = rect.bottom() - 4.0 - up * (rect.height() - 8.0);
        let right = time.x(note.start.saturating_add(note.len)) - 1.0;
        let bar = Rect::from_min_max(
            pos2(time.x(note.start), y - 1.5),
            pos2(right.min(end), y + 1.5),
        );
        painter.rect_filled(bar, 0.0, colour);
    }
}

/// A channel's colour, mute, pan, volume, name and mixer track.
fn controls(app: &mut FaderApp, ui: &mut egui::Ui, index: usize, action: &mut Option<RowAction>) {
    let last_mixer_track = app.project.mixer.len().saturating_sub(1);
    let colour = widgets::channel_colour(&app.project, index);
    // It turns green for a moment when the channel is played by hand.
    let colour = if app.recently_played(index) {
        theme::SIGNAL
    } else {
        colour
    };
    let (swatch, swatch_response) = ui.allocate_exact_size(SWATCH, Sense::click());
    ui.painter().rect_filled(swatch, theme::ROUNDING, colour);
    let swatch = swatch_response.on_hover_text("Channel colour");
    colour_picker(app, ui, index, &swatch);
    let mut automate = None;
    let channel = &mut app.project.channels[index];
    let mut on = !channel.mute;
    let led = widgets::led(ui, &mut on, "Mute");
    widgets::automate_menu(&led, AutoTarget::ChannelOn(index), &mut automate);
    channel.mute = !on;
    let pan = widgets::knob(ui, &mut channel.pan, -1.0..=1.0, 0.0, "Pan");
    widgets::automate_menu(&pan, AutoTarget::ChannelPan(index), &mut automate);
    let volume = widgets::knob(ui, &mut channel.volume, 0.0..=1.25, 0.8, "Volume");
    widgets::automate_menu(&volume, AutoTarget::ChannelVolume(index), &mut automate);
    let name = vec2(NAME_WIDTH, STEP_HEIGHT);
    let response = ui
        .allocate_ui_with_layout(
            name,
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_width(NAME_WIDTH);
                ui.add(
                    egui::Label::new(channel.name.as_str())
                        .truncate()
                        .selectable(false)
                        .sense(Sense::click()),
                )
            },
        )
        .inner;
    let mix = ui
        .add(
            egui::DragValue::new(&mut channel.mixer_track)
                .range(0..=last_mixer_track)
                .prefix("Mix "),
        )
        .on_hover_text("Mixer track (0 is the master) · mouse wheel to change");
    if mix.hovered() {
        channel.mixer_track =
            wheel_through_mixer(ui, mix.id, channel.mixer_track, last_mixer_track);
    }
    if let Some(target) = automate {
        app.automate(target);
    }
    if response.clicked() {
        app.view.selected = index;
    }
    response.context_menu(|ui| {
        app.view.selected = index;
        let sampler = app.project.channels.get(index);
        if sampler.is_some_and(|c| fader_core::audio_edit::audio_path(c).is_some())
            && ui.button("Edit audio (trim, chop)…").clicked()
        {
            app.edit_pattern_audio(app.view.pattern, index);
            ui.close_menu();
        }
        if ui.button("Clone").clicked() {
            *action = Some(RowAction::Clone(index));
            ui.close_menu();
        }
        if ui.button("Delete").clicked() {
            *action = Some(RowAction::Delete(index));
            ui.close_menu();
        }
    });
}

/// Clicking a channel's colour opens the palette to pick another.
fn colour_picker(app: &mut FaderApp, ui: &mut egui::Ui, index: usize, swatch: &egui::Response) {
    let popup = ui.make_persistent_id(("channel_colour", index));
    if swatch.clicked() {
        ui.memory_mut(|memory| memory.toggle_popup(popup));
    }
    let close = egui::PopupCloseBehavior::CloseOnClick;
    egui::popup_below_widget(ui, popup, swatch, close, |ui| {
        ui.set_min_width(fader_midi::CHANNEL_COLOUR_COUNT as f32 * (PALETTE_SWATCH + 4.0));
        ui.horizontal(|ui| {
            for place in 0..fader_midi::CHANNEL_COLOUR_COUNT {
                let (rect, response) =
                    ui.allocate_exact_size(vec2(PALETTE_SWATCH, PALETTE_SWATCH), Sense::click());
                ui.painter()
                    .rect_filled(rect, 2.0, widgets::palette_colour(place));
                if response.clicked() {
                    if let Some(channel) = app.project.channels.get_mut(index) {
                        channel.colour = Some(place);
                    }
                }
            }
        });
    });
}

fn steps(
    app: &mut FaderApp,
    ui: &mut egui::Ui,
    across: Rect,
    channel: usize,
    time: Timeline,
    playing_step: Option<u32>,
) {
    let pattern = app.view.pattern;
    let colour = widgets::channel_colour(&app.project, channel);
    let top = across.center().y - STEP_HEIGHT / 2.0;
    for step in time.seen() {
        let hits = app.project.step_hits(pattern, channel, step);
        let on = hits > 0;
        // A pixel left over on each side keeps the steps apart.
        let from = pos2(time.x(step * TICKS_PER_STEP) + 1.0, top);
        let rect = Rect::from_min_size(from, vec2(time.step_width - 2.0, STEP_HEIGHT));
        let id = ui.id().with(("step", channel, step));
        let response = ui.interact(rect, id, Sense::click());
        let fill = if on {
            colour
        } else {
            theme::STEP_OFF[(step / 4 % 2) as usize]
        };
        let painter = ui.painter();
        painter.rect_filled(rect, theme::ROUNDING, fill);
        if playing_step == Some(step) || response.hovered() {
            painter.rect_stroke(
                rect.shrink(0.5),
                theme::ROUNDING,
                theme::stroke(1.0, theme::PLAYHEAD),
            );
        }
        draw_roll(ui, rect, hits);
        response.context_menu(|ui| roll_menu(app, ui, channel, step));
        if let Some(on) = paint_stroke(ui, &response, rect, on) {
            app.project.set_step(pattern, channel, step, on);
            app.view.selected = channel;
        }
    }
}

/// Marks a rolled step with a notch between each of its hits.
fn draw_roll(ui: &egui::Ui, rect: egui::Rect, hits: usize) {
    if hits < 2 {
        return;
    }
    let stroke = theme::stroke(1.0, theme::PANEL);
    let inner = rect.shrink2(vec2(0.0, rect.height() * 0.25));
    for i in 1..hits {
        let x = rect.left() + rect.width() * i as f32 / hits as f32;
        ui.painter().vline(x, inner.y_range(), stroke);
    }
}

/// Right-click on a step: roll it into even repeats, rising or falling.
fn roll_menu(app: &mut FaderApp, ui: &mut egui::Ui, channel: usize, step: u32) {
    let id = egui::Id::new("roll_ramp");
    let mut ramp: Ramp = ui.data(|d| d.get_temp(id)).unwrap_or(Ramp::Flat);
    ui.label(egui::RichText::new("Roll this step").strong());
    ui.horizontal(|ui| {
        for choice in Ramp::ALL {
            crate::widgets::pick_value(ui, &mut ramp, choice, choice.label())
                .on_hover_text("How the hits' velocity runs across the roll");
        }
    });
    ui.data_mut(|d| d.insert_temp(id, ramp));
    ui.horizontal(|ui| {
        for count in ROLLS {
            let label = if count == 1 {
                "1".to_string()
            } else {
                format!("×{count}")
            };
            let tip = match count {
                1 => "One hit",
                3 | 6 => "Triplet roll",
                _ => "Even roll",
            };
            if ui.button(label).on_hover_text(tip).clicked() {
                app.project
                    .roll_step(app.view.pattern, channel, step, count, ramp);
                app.view.selected = channel;
                ui.close_menu();
            }
        }
    });
}

/// Painting steps: pressing a step starts a stroke that turns steps on (if
/// it was off) or off (if it was on); every step the pointer then passes
/// over while the button is held is set the same way. Returns what to set
/// this step to, if anything.
fn paint_stroke(
    ui: &egui::Ui,
    response: &egui::Response,
    rect: egui::Rect,
    on: bool,
) -> Option<bool> {
    let id = egui::Id::new("rack_paint");
    let (down, pointer) = ui.input(|i| (i.pointer.primary_down(), i.pointer.latest_pos()));
    let stroke: Option<bool> = ui.data(|d| d.get_temp(id)).flatten();
    if !down {
        if stroke.is_some() {
            ui.data_mut(|d| d.insert_temp::<Option<bool>>(id, None));
        }
        return None;
    }
    match stroke {
        None if response.is_pointer_button_down_on() => {
            ui.data_mut(|d| d.insert_temp(id, Some(!on)));
            Some(!on)
        }
        Some(paint) if pointer.is_some_and(|p| rect.contains(p)) && on != paint => Some(paint),
        _ => None,
    }
}

/// Wheel movement, in points, that moves the Mix box one mixer channel.
const WHEEL_STEP: f32 = 40.0;

/// Moves `track` with the mouse wheel over the Mix box (up for the next
/// channel), keeping what the wheel moved toward the next step. The wheel is
/// used up here, so the rack does not scroll at the same time.
fn wheel_through_mixer(ui: &egui::Ui, id: egui::Id, track: usize, last: usize) -> usize {
    let delta = ui.input(|i| i.raw_scroll_delta.y);
    if delta == 0.0 {
        return track;
    }
    ui.ctx().input_mut(|i| {
        i.raw_scroll_delta = egui::Vec2::ZERO;
        i.smooth_scroll_delta = egui::Vec2::ZERO;
    });
    let held: f32 = ui.data(|d| d.get_temp(id).unwrap_or(0.0));
    let (moved, kept) = wheel_steps(held + delta, WHEEL_STEP);
    ui.data_mut(|d| d.insert_temp(id, kept));
    stepped_track(track, moved, last)
}

/// Whole steps in `wheel` points of wheel movement, and what is left over.
fn wheel_steps(wheel: f32, step: f32) -> (i64, f32) {
    let steps = (wheel / step).trunc();
    (steps as i64, wheel - steps * step)
}

/// `track` moved `steps` channels, staying between the master and `last`.
fn stepped_track(track: usize, steps: i64, last: usize) -> usize {
    (track as i64 + steps).clamp(0, last as i64) as usize
}

#[cfg(test)]
mod wheel_tests {
    use super::*;
    use fader_core::Channel;

    #[test]
    fn a_melody_shows_its_notes_and_a_drum_always_its_steps() {
        let mut p = Project::new();
        let drum = p.add_channel(Channel::sampler("Kick", None));
        let synth = p.add_channel(Channel::synth("Lead"));
        for channel in [drum, synth] {
            p.toggle_step(0, channel, 0);
            assert!(!melody(&p, 0, channel), "plain steps");
            p.patterns[0].notes_mut(channel)[0].pitch = ROOT_NOTE + 3;
        }
        assert!(!melody(&p, 0, drum));
        assert!(melody(&p, 0, synth));
        p.patterns[0].notes_mut(synth)[0].pitch = ROOT_NOTE;
        p.patterns[0].notes_mut(synth)[0].len = TICKS_PER_STEP * 4;
        assert!(melody(&p, 0, synth), "a held note");
    }

    #[test]
    fn a_wheel_notch_moves_one_channel_and_small_moves_add_up() {
        assert_eq!(wheel_steps(40.0, 40.0), (1, 0.0));
        assert_eq!(wheel_steps(-85.0, 40.0), (-2, -5.0));
        assert_eq!(wheel_steps(15.0, 40.0), (0, 15.0), "kept for next time");
    }

    #[test]
    fn the_mix_box_stops_at_the_master_and_the_last_channel() {
        assert_eq!(stepped_track(3, 1, 8), 4);
        assert_eq!(stepped_track(0, -1, 8), 0);
        assert_eq!(stepped_track(8, 2, 8), 8);
    }
}
