//! The FLkey panel: which mode the pads are in, and the sixteen pads as they
//! are lit on the controller (top row first), so the keyboard can be read at
//! a glance from the screen.

use crate::app::FaderApp;
use crate::{theme, widgets};
use eframe::egui::{self, vec2, Color32, RichText, Sense};
use fader_core::TICKS_PER_STEP;
use fader_midi::{PadMode, PAD_COUNT};
use std::sync::atomic::Ordering;

const PAD_GAP: f32 = 4.0;
const PADS_PER_ROW: usize = 8;
const PAD_ROUNDING: f32 = 4.0;
const INSTRUMENT_PAD: Color32 = Color32::from_rgb(0x3f, 0x7f, 0xe0);
const EMPTY_PAD: Color32 = Color32::from_rgb(0x20, 0x22, 0x29);
/// How much of its colour a pad keeps when it is assigned but not lit.
const DIM: f32 = 0.45;

pub fn panel(app: &mut FaderApp, ui: &mut egui::Ui) {
    let connected = app.midi.ports.iter().any(|p| p.contains("FLkey"));
    let (dot, label) = if connected {
        (theme::LED_ON, "connected")
    } else {
        (theme::TEXT_DIM, "not connected")
    };
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
        ui.painter().circle_filled(rect.center(), 4.0, dot);
        ui.label(RichText::new(format!("FLkey Mini · {label}")).color(theme::TEXT_DIM));
    });
    mode_buttons(app, ui);
    ui.add_space(6.0);
    pads(app, ui);
}

fn mode_buttons(app: &mut FaderApp, ui: &mut egui::Ui) {
    let current = app.pads.mode();
    ui.horizontal(|ui| {
        for mode in PadMode::ALL {
            let short = match mode {
                PadMode::Rack => "Rack",
                PadMode::Instrument => "Instrument",
                PadMode::Sequencer => "Sequencer",
            };
            if ui
                .selectable_label(current == mode, short)
                .on_hover_text(mode.label())
                .clicked()
            {
                app.set_pad_mode(mode, false);
            }
        }
    });
}

/// The colour a pad shows on screen, matching its light on the controller.
fn pad_colour(app: &FaderApp, mode: PadMode, pad: usize, playhead: Option<usize>) -> Color32 {
    if app.pad_held[pad] {
        return Color32::WHITE;
    }
    let selected = app.view.selected;
    match mode {
        PadMode::Rack if pad < app.project.channels.len() => {
            let colour = widgets::channel_colour(&app.project, pad);
            if app.recently_played(pad) {
                colour
            } else {
                colour.gamma_multiply(DIM)
            }
        }
        PadMode::Rack => EMPTY_PAD,
        PadMode::Instrument => INSTRUMENT_PAD.gamma_multiply(DIM),
        PadMode::Sequencer if playhead == Some(pad) => Color32::WHITE,
        PadMode::Sequencer if app.project.step_on(app.view.pattern, selected, pad as u32) => {
            widgets::channel_colour(&app.project, selected)
        }
        PadMode::Sequencer => EMPTY_PAD,
    }
}

fn pads(app: &FaderApp, ui: &mut egui::Ui) {
    let mode = app.pads.mode();
    let playing = app.shared.playing.load(Ordering::Relaxed) && app.view.pattern_mode();
    let playhead = playing
        .then(|| (app.shared.tick.load(Ordering::Relaxed) / TICKS_PER_STEP) as usize % PAD_COUNT);
    let width = ui.available_width().min(360.0);
    let side = ((width - PAD_GAP * (PADS_PER_ROW - 1) as f32) / PADS_PER_ROW as f32).max(8.0);
    let rows = PAD_COUNT / PADS_PER_ROW;
    let size = vec2(width, side * rows as f32 + PAD_GAP * (rows - 1) as f32);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(rect);
    for pad in 0..PAD_COUNT {
        let (row, column) = (pad / PADS_PER_ROW, pad % PADS_PER_ROW);
        let min = rect.min + vec2(column as f32, row as f32) * (side + PAD_GAP);
        let pad_rect = egui::Rect::from_min_size(min, vec2(side, side));
        painter.rect_filled(pad_rect, PAD_ROUNDING, pad_colour(app, mode, pad, playhead));
    }
}
