//! The channel rack: one row per instrument with a step sequencer.

use crate::app::FaderApp;
use crate::{gauges, theme, widgets};
use eframe::egui::{self, vec2, Button, Sense};
use fader_core::groove::{Ramp, ROLLS};
use fader_core::{AutoTarget, Channel, MAX_PATTERN_BARS, STEPS_PER_BAR, TICKS_PER_STEP};
use std::path::PathBuf;
use std::sync::atomic::Ordering;

const STEP_SIZE: egui::Vec2 = vec2(15.0, 22.0);
const NAME_WIDTH: f32 = 120.0;
/// Room taken by the mute light, knobs, name and mixer-track box of a row.
const CONTROLS_WIDTH: f32 = 310.0;
const SWATCH_WIDTH: f32 = 12.0;
const PALETTE_SWATCH: f32 = 18.0;
const MAX_RACK_WIDTH: f32 = 900.0;

enum RowAction {
    Delete(usize),
    Clone(usize),
}

/// The channel rack as a docked panel. A sample dropped anywhere on the
/// panel becomes a new channel.
pub fn panel(app: &mut FaderApp, ui: &mut egui::Ui) {
    let area = ui.max_rect();
    body(app, ui);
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
    .rect_stroke(rack, 4.0, theme::stroke(2.0, theme::ACCENT));
    if released {
        if let Some(path) = egui::DragAndDrop::take_payload::<PathBuf>(ctx) {
            app.add_sampler_channel(&path);
        }
    }
}

fn body(app: &mut FaderApp, ui: &mut egui::Ui) {
    let pattern = app.view.pattern;
    if let Some(p) = app.project.patterns.get_mut(pattern) {
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut p.name).desired_width(140.0));
            ui.add(
                egui::DragValue::new(&mut p.bars)
                    .range(1..=MAX_PATTERN_BARS)
                    .suffix(" bar(s)"),
            )
            .on_hover_text("Pattern length");
            widgets::knob(ui, &mut p.swing, 0.0..=1.0, 0.0, "Swing").on_hover_text(
                "Pushes every second 16th late: about 66% is a triplet shuffle. \
                 Double-click to reset",
            );
            ui.label(format!("Swing {:.0}%", p.swing * 100.0));
        });
    }
    ui.separator();
    // The step under the playhead, to light up while the pattern plays.
    let playing_step = (app.is_playing() && app.view.pattern_mode())
        .then(|| app.shared.tick.load(Ordering::Relaxed) / TICKS_PER_STEP);
    let mut action = None;
    // Wide enough for one bar's steps without scrolling; longer patterns scroll.
    let steps = app.project.patterns.get(pattern).map_or(1, |p| p.bars) * STEPS_PER_BAR;
    let row_width = CONTROLS_WIDTH + steps as f32 * (STEP_SIZE.x + 2.75);
    ui.set_min_width(row_width.min(MAX_RACK_WIDTH));
    egui::ScrollArea::horizontal()
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for index in 0..app.project.channels.len() {
                ui.horizontal(|ui| row(app, ui, index, playing_step, &mut action));
            }
        });
    ui.separator();
    ui.menu_button("+", |ui| {
        if ui.button("Sample from the packs…").clicked() {
            ui.close_menu();
            app.add_channel_from_file();
        }
        if ui.button("Empty sampler").clicked() {
            ui.close_menu();
            app.view.selected = app.project.add_channel(Channel::sampler("Sampler", None));
            app.view.show_channel = true;
        }
        if ui.button("Bass synth").clicked() {
            ui.close_menu();
            app.view.selected = app.project.add_channel(Channel::bass("Bass"));
            app.view.show_channel = true;
        }
        if ui.button("Synth").clicked() {
            ui.close_menu();
            app.view.selected = app.project.add_channel(Channel::synth("Synth"));
        }
        ui.add_enabled(false, Button::new("VST plugin…"))
            .on_disabled_hover_text("Plugin hosting is not built yet");
    })
    .response
    .on_hover_text("Add a channel");
    match action {
        Some(RowAction::Delete(index)) => app.project.remove_channel(index),
        Some(RowAction::Clone(index)) => {
            if let Some(copy) = app.project.clone_channel(index) {
                app.view.selected = copy;
            }
        }
        None => {}
    }
}

fn row(
    app: &mut FaderApp,
    ui: &mut egui::Ui,
    index: usize,
    playing_step: Option<u32>,
    action: &mut Option<RowAction>,
) {
    let last_mixer_track = app.project.mixer.len().saturating_sub(1);
    let colour = widgets::channel_colour(&app.project, index);
    let lit = app.recently_played(index);
    // The channel's colour; it turns white for a moment when the channel is played.
    let (swatch, swatch_response) =
        ui.allocate_exact_size(vec2(SWATCH_WIDTH, STEP_SIZE.y), Sense::click());
    ui.painter()
        .rect_filled(swatch, 2.0, if lit { egui::Color32::WHITE } else { colour });
    colour_picker(
        app,
        ui,
        index,
        &swatch_response.on_hover_text("Channel colour"),
    );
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
    let name = Button::new(channel.name.as_str())
        .selected(app.view.selected == index)
        .truncate();
    let name = if lit {
        name.fill(colour.gamma_multiply(0.75))
    } else {
        name
    };
    let response = ui.add_sized([NAME_WIDTH, STEP_SIZE.y], name);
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
    if response.double_clicked() {
        app.view.show_piano = true;
    }
    response.context_menu(|ui| {
        app.view.selected = index;
        if ui.button("Piano roll").clicked() {
            app.view.show_piano = true;
            ui.close_menu();
        }
        let sampler = app.project.channels.get(index);
        if sampler.is_some_and(|c| fader_core::audio_edit::audio_path(c).is_some())
            && ui.button("Edit audio (trim, chop)…").clicked()
        {
            app.edit_pattern_audio(app.view.pattern, index);
            ui.close_menu();
        }
        if ui.button("Channel settings").clicked() {
            app.view.show_channel = true;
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
    steps(app, ui, index, playing_step);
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

fn steps(app: &mut FaderApp, ui: &mut egui::Ui, channel: usize, playing_step: Option<u32>) {
    let pattern = app.view.pattern;
    let count = app.project.patterns.get(pattern).map_or(1, |p| p.bars) * STEPS_PER_BAR;
    ui.spacing_mut().item_spacing.x = 2.0;
    for step in 0..count {
        if step > 0 && step % 4 == 0 {
            ui.add_space(3.0);
        }
        let hits = app.project.step_hits(pattern, channel, step);
        let on = hits > 0;
        let (rect, response) = ui.allocate_exact_size(STEP_SIZE, Sense::click());
        let beat_group = (step / 4 % 2) as usize;
        draw_step(
            ui,
            rect,
            on,
            beat_group,
            widgets::channel_colour(&app.project, channel),
        );
        draw_roll(ui, rect, hits);
        response.context_menu(|ui| roll_menu(app, ui, channel, step));
        if playing_step == Some(step) {
            ui.painter()
                .rect_stroke(rect, STEP_ROUNDING, theme::stroke(1.5, theme::PLAYHEAD));
        }
        if let Some(on) = paint_stroke(ui, &response, rect, on) {
            app.project.set_step(pattern, channel, step, on);
            app.view.selected = channel;
        }
    }
}

const STEP_ROUNDING: f32 = 3.0;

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
            ui.selectable_value(&mut ramp, choice, choice.label())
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

/// A step lit in its channel's colour, fading from a light top, or dark
/// with the beat's shade when off.
fn draw_step(ui: &egui::Ui, rect: egui::Rect, on: bool, beat_group: usize, colour: egui::Color32) {
    let painter = ui.painter();
    if on {
        let colour = colour.gamma_multiply([1.0, 0.85][beat_group]);
        gauges::glow(painter, rect, STEP_ROUNDING, colour, 6.0);
        let top = gauges::blend(egui::Color32::WHITE, colour, 0.3);
        let bottom = gauges::blend(colour, theme::PANEL, 0.7);
        gauges::fade_rect(painter, rect, STEP_ROUNDING, top, bottom);
    } else {
        let off = theme::STEP_OFF[beat_group];
        let top = gauges::blend(egui::Color32::WHITE, off, 0.12);
        let bottom = gauges::blend(off, theme::PANEL, 0.6);
        gauges::fade_rect(painter, rect, STEP_ROUNDING, top, bottom);
    }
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
