//! The lane under the piano roll: one stem per note showing its volume or
//! its pan. Click or drag across the lane to set them.

use crate::app::FaderApp;
use crate::piano_roll::KEYS_WIDTH;
use crate::theme;
use eframe::egui::{self, pos2, vec2, Align2, Rect, Sense};
use fader_core::{Note, TICKS_PER_STEP};

pub const HEIGHT: f32 = 64.0;
/// Room above and below the stems.
const MARGIN: f32 = 6.0;
/// How near a note's start the pointer must be, on screen, to set it.
const REACH: f32 = 10.0;
/// Pan this close to the middle snaps to it.
const PAN_CENTRE: f32 = 0.08;
const MAX_VELOCITY: f32 = 127.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lane {
    #[default]
    Volume,
    Pan,
}

impl Lane {
    pub const ALL: [Lane; 2] = [Lane::Volume, Lane::Pan];

    pub fn label(self) -> &'static str {
        match self {
            Lane::Volume => "Volume",
            Lane::Pan => "Pan",
        }
    }

    /// Where a note's stem ends, from 0 (bottom) to 1 (top).
    fn value(self, note: &Note) -> f32 {
        match self {
            Lane::Volume => note.vel as f32 / MAX_VELOCITY,
            Lane::Pan => (note.pan + 1.0) / 2.0,
        }
    }

    fn set(self, note: &mut Note, value: f32) {
        let value = value.clamp(0.0, 1.0);
        match self {
            Lane::Volume => {
                note.vel = (value * MAX_VELOCITY).round().clamp(1.0, MAX_VELOCITY) as u8
            }
            Lane::Pan => {
                let pan = value * 2.0 - 1.0;
                note.pan = if pan.abs() < PAN_CENTRE { 0.0 } else { pan };
            }
        }
    }

    /// Where stems start: the bottom for volume, the middle for pan.
    fn rest(self) -> f32 {
        match self {
            Lane::Volume => 0.0,
            Lane::Pan => 0.5,
        }
    }
}

/// Sets the value of the notes that start nearest `tick`, if any start
/// within `reach` ticks of it. Notes that start together are set together.
/// Slide notes make no sound of their own, so they are left out.
fn apply(notes: &mut [Note], lane: Lane, tick: i64, reach: i64, value: f32) -> bool {
    let distance = |start: u32| (i64::from(start) - tick).abs();
    let nearest = notes
        .iter()
        .filter(|n| !n.slide)
        .map(|n| n.start)
        .min_by_key(|&s| distance(s));
    let Some(start) = nearest else {
        return false;
    };
    if distance(start) > reach {
        return false;
    }
    for note in notes.iter_mut().filter(|n| n.start == start && !n.slide) {
        lane.set(note, value);
    }
    true
}

/// `step_width` and `scroll_x` keep the lane lined up with the notes above.
pub fn show(app: &mut FaderApp, ui: &mut egui::Ui, step_width: f32, scroll_x: f32) {
    let lane = app.piano.lane;
    let size = vec2(ui.available_width(), HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let area = Rect::from_min_max(pos2(rect.left() + KEYS_WIDTH, rect.top()), rect.max);
    let origin = area.left() - scroll_x;
    let (top, bottom) = (area.top() + MARGIN, area.bottom() - MARGIN);
    let height_of = |value: f32| bottom - value * (bottom - top);
    let (pattern, channel) = (app.view.pattern, app.view.selected);
    let colour = crate::widgets::channel_colour(&app.project, channel);
    let Some(notes) = app
        .project
        .patterns
        .get_mut(pattern)
        .map(|p| p.notes_mut(channel))
    else {
        return;
    };
    let pointer = ui.input(|i| i.pointer.interact_pos());
    if response.dragged() || response.clicked() {
        if let Some(at) = pointer.filter(|at| at.x >= area.left()) {
            let ticks_per_pixel = TICKS_PER_STEP as f32 / step_width;
            let tick = ((at.x - origin) * ticks_per_pixel) as i64;
            let value = (bottom - at.y) / (bottom - top);
            apply(notes, lane, tick, (REACH * ticks_per_pixel) as i64, value);
        }
    }

    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, crate::theme::ROUNDING, theme::WELL);
    painter.text(
        rect.left_center() + vec2(6.0, 0.0),
        Align2::LEFT_CENTER,
        lane.label(),
        crate::theme::font(crate::theme::SMALL),
        theme::TEXT_DIM,
    );
    let rest = height_of(lane.rest());
    painter.hline(area.x_range(), rest, theme::stroke(1.0, theme::GRID_STRONG));
    let painter = painter.with_clip_rect(area);
    for note in notes.iter().filter(|n| !n.slide) {
        let x = origin + note.start as f32 / TICKS_PER_STEP as f32 * step_width;
        if x < area.left() - 4.0 || x > area.right() + 4.0 {
            continue;
        }
        let tip = pos2(x, height_of(lane.value(note)));
        painter.line_segment([pos2(x, rest), tip], theme::stroke(2.0, colour));
        painter.circle_filled(tip, 3.0, colour);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(start: u32, pitch: u8) -> Note {
        Note {
            start,
            len: TICKS_PER_STEP,
            pitch,
            vel: 100,
            pan: 0.0,
            slide: false,
        }
    }

    #[test]
    fn the_nearest_notes_are_set_and_far_ones_left() {
        let mut notes = [note(0, 60), note(0, 64), note(96, 60)];
        assert!(apply(&mut notes, Lane::Volume, 5, 10, 0.5));
        assert_eq!((notes[0].vel, notes[1].vel, notes[2].vel), (64, 64, 100));
        assert!(!apply(&mut notes, Lane::Volume, 50, 10, 1.0));
        assert!(!apply(&mut [], Lane::Volume, 0, 10, 1.0));
        let mut slide = [Note {
            slide: true,
            ..note(0, 60)
        }];
        assert!(!apply(&mut slide, Lane::Volume, 0, 10, 0.5));
        assert_eq!(slide[0].vel, 100);
    }

    #[test]
    fn volume_never_reaches_silence_and_pan_snaps_to_the_middle() {
        let mut one = note(0, 60);
        Lane::Volume.set(&mut one, -3.0);
        assert_eq!(one.vel, 1);
        Lane::Pan.set(&mut one, 1.0);
        assert_eq!(one.pan, 1.0);
        Lane::Pan.set(&mut one, 0.52);
        assert_eq!(one.pan, 0.0);
        Lane::Pan.set(&mut one, 0.25);
        assert_eq!(one.pan, -0.5);
        assert_eq!(Lane::Pan.value(&one), 0.25);
    }
}
