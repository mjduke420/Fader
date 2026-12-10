//! The channel rack: one row per instrument with a step sequencer.

use crate::app::FaderApp;
use crate::{theme, widgets};
use eframe::egui::{self, vec2, Button, Sense};
use fader_core::{Channel, MAX_PATTERN_BARS, STEPS_PER_BAR, TICKS_PER_STEP};
use std::sync::atomic::Ordering;

const STEP_SIZE: egui::Vec2 = vec2(15.0, 22.0);
const NAME_WIDTH: f32 = 120.0;
/// Room taken by the mute light, knobs, name and mixer-track box of a row.
const CONTROLS_WIDTH: f32 = 290.0;
const MAX_RACK_WIDTH: f32 = 900.0;

enum RowAction {
    Delete(usize),
    Clone(usize),
}

pub fn show(app: &mut FaderApp, ctx: &egui::Context) {
    let mut open = app.view.show_rack;
    egui::Window::new("Channel rack")
        .open(&mut open)
        .default_pos([250.0, 64.0])
        .resizable(false)
        .show(ctx, |ui| body(app, ui));
    app.view.show_rack = open;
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
        });
    }
    ui.separator();
    // The step under the playhead, to light up while the pattern plays.
    let playing_step = (app.is_playing() && !app.view.song_mode)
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
    ui.horizontal(|ui| {
        if ui.button("+ Sampler").clicked() {
            app.view.selected = app.project.add_channel(Channel::sampler("Sampler", None));
            app.view.show_channel = true;
        }
        if ui.button("+ Synth").clicked() {
            app.view.selected = app.project.add_channel(Channel::synth("Synth"));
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
}

fn row(
    app: &mut FaderApp,
    ui: &mut egui::Ui,
    index: usize,
    playing_step: Option<u32>,
    action: &mut Option<RowAction>,
) {
    let last_mixer_track = app.project.mixer.len().saturating_sub(1);
    let channel = &mut app.project.channels[index];
    let mut on = !channel.mute;
    widgets::led(ui, &mut on, "Mute");
    channel.mute = !on;
    widgets::knob(ui, &mut channel.pan, -1.0..=1.0, 0.0, "Pan");
    widgets::knob(ui, &mut channel.volume, 0.0..=1.25, 0.8, "Volume");
    let name = Button::new(channel.name.as_str())
        .selected(app.view.selected == index)
        .truncate();
    let response = ui.add_sized([NAME_WIDTH, STEP_SIZE.y], name);
    ui.add(
        egui::DragValue::new(&mut channel.mixer_track)
            .range(0..=last_mixer_track)
            .prefix("Mix "),
    )
    .on_hover_text("Mixer track (0 is the master)");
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

fn steps(app: &mut FaderApp, ui: &mut egui::Ui, channel: usize, playing_step: Option<u32>) {
    let pattern = app.view.pattern;
    let count = app.project.patterns.get(pattern).map_or(1, |p| p.bars) * STEPS_PER_BAR;
    ui.spacing_mut().item_spacing.x = 2.0;
    for step in 0..count {
        if step > 0 && step % 4 == 0 {
            ui.add_space(3.0);
        }
        let on = app.project.step_on(pattern, channel, step);
        let (rect, response) = ui.allocate_exact_size(STEP_SIZE, Sense::click());
        let beat_group = (step / 4 % 2) as usize;
        let colour = if on {
            theme::STEP_ON[beat_group]
        } else {
            theme::STEP_OFF[beat_group]
        };
        ui.painter().rect_filled(rect, 2.0, colour);
        if playing_step == Some(step) {
            ui.painter()
                .rect_stroke(rect, 2.0, theme::stroke(1.5, theme::PLAYHEAD));
        }
        if response.clicked() {
            app.project.toggle_step(pattern, channel, step);
            app.view.selected = channel;
        }
    }
}
