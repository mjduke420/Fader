//! The piano roll: notes of the selected channel in the current pattern.
//! Click to add a note, drag to move it, drag its right edge to resize,
//! right-click to delete.

use crate::app::FaderApp;
use crate::{theme, widgets};
use eframe::egui::{self, pos2, vec2, Align2, FontId, PointerButton, Pos2, Rect, Sense};
use fader_core::{Note, ROOT_NOTE, STEPS_PER_BAR, TICKS_PER_STEP};
use std::sync::atomic::Ordering;

const KEY_HEIGHT: f32 = 14.0;
const STEP_WIDTH: f32 = 22.0;
const KEYS_WIDTH: f32 = 52.0;
const LOWEST: u8 = 24;
const HIGHEST: u8 = 107;
/// Pixels from a note's right edge that grab it for resizing.
const RESIZE_GRIP: f32 = 6.0;

#[derive(Default)]
pub struct PianoState {
    drag: Option<Drag>,
    /// Length given to new notes: that of the last note edited.
    last_len: u32,
    scrolled_to_root: bool,
}

struct Drag {
    /// The (pattern, channel) the dragged note belongs to.
    view: (usize, usize),
    index: usize,
    resize: bool,
    /// Ticks between the note's start and where it was grabbed.
    grab: i64,
}

/// Maps between ticks/pitches and screen positions.
#[derive(Clone, Copy)]
struct Grid {
    origin: Pos2,
}

impl Grid {
    fn x(self, tick: u32) -> f32 {
        self.origin.x + tick as f32 / TICKS_PER_STEP as f32 * STEP_WIDTH
    }

    fn y(self, pitch: u8) -> f32 {
        self.origin.y + (HIGHEST - pitch.clamp(LOWEST, HIGHEST)) as f32 * KEY_HEIGHT
    }

    fn tick(self, x: f32) -> i64 {
        ((x - self.origin.x) / STEP_WIDTH * TICKS_PER_STEP as f32) as i64
    }

    fn pitch(self, y: f32) -> u8 {
        let row = ((y - self.origin.y) / KEY_HEIGHT)
            .floor()
            .clamp(0.0, (HIGHEST - LOWEST) as f32);
        HIGHEST - row as u8
    }

    fn note_rect(self, note: &Note) -> Rect {
        let top = self.y(note.pitch);
        Rect::from_min_max(
            pos2(self.x(note.start), top + 1.0),
            pos2(
                self.x(note.start.saturating_add(note.len)),
                top + KEY_HEIGHT - 1.0,
            ),
        )
    }

    /// The topmost note under a point, and whether the point is on its resize grip.
    fn hit(self, notes: &[Note], point: Pos2) -> Option<(usize, bool)> {
        notes.iter().enumerate().rev().find_map(|(index, note)| {
            let rect = self.note_rect(note);
            // Notes outside the visible range are not drawn, so not clickable.
            ((LOWEST..=HIGHEST).contains(&note.pitch) && rect.contains(point))
                .then(|| (index, point.x > rect.right() - RESIZE_GRIP))
        })
    }
}

fn snap(tick: i64) -> u32 {
    let step = TICKS_PER_STEP as i64;
    (tick.max(0) / step * step) as u32
}

pub fn show(app: &mut FaderApp, ctx: &egui::Context) {
    let mut open = app.view.show_piano;
    let channel = app
        .project
        .channels
        .get(app.view.selected)
        .map_or("no channel", |c| c.name.as_str());
    egui::Window::new(format!("Piano roll · {channel}"))
        .id(egui::Id::new("piano_roll"))
        .open(&mut open)
        .default_pos([250.0, 410.0])
        .default_size([500.0, 380.0])
        .show(ctx, |ui| body(app, ui));
    app.view.show_piano = open;
}

fn body(app: &mut FaderApp, ui: &mut egui::Ui) {
    if app.project.channels.is_empty() {
        ui.label("Add a channel to write notes for it.");
        return;
    }
    let (pattern, channel) = (app.view.pattern, app.view.selected);
    let bars = app.project.patterns.get(pattern).map_or(1, |p| p.bars);
    let total_ticks = bars * STEPS_PER_BAR * TICKS_PER_STEP;
    let size = vec2(
        KEYS_WIDTH + (bars * STEPS_PER_BAR) as f32 * STEP_WIDTH,
        (HIGHEST - LOWEST + 1) as f32 * KEY_HEIGHT,
    );
    egui::ScrollArea::both()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
            let grid = Grid {
                origin: pos2(rect.left() + KEYS_WIDTH, rect.top()),
            };
            if !app.piano.scrolled_to_root {
                let root_row = Rect::from_min_size(
                    pos2(rect.left(), grid.y(ROOT_NOTE)),
                    vec2(1.0, KEY_HEIGHT),
                );
                ui.scroll_to_rect(root_row, Some(egui::Align::Center));
                app.piano.scrolled_to_root = true;
            }
            let keys_left = ui.clip_rect().left().max(rect.left());
            interact(app, ui, &response, grid, keys_left, total_ticks);

            let painter = ui.painter_at(rect);
            paint_grid(&painter, ui.clip_rect(), rect, grid, bars);
            let notes = app
                .project
                .patterns
                .get(pattern)
                .map_or(&[][..], |p| p.notes(channel));
            for note in notes
                .iter()
                .filter(|n| (LOWEST..=HIGHEST).contains(&n.pitch))
            {
                let note_rect = grid.note_rect(note);
                painter.rect_filled(note_rect, 2.0, theme::NOTE);
                painter.rect_stroke(note_rect, 2.0, theme::stroke(1.0, theme::GRID_STRONG));
            }
            if app.is_playing() && !app.view.song_mode {
                let x = grid.x(app.shared.tick.load(Ordering::Relaxed));
                painter.vline(x, rect.y_range(), theme::stroke(1.5, theme::PLAYHEAD));
            }
            paint_keys(&painter, ui.clip_rect(), keys_left, grid);
        });
}

fn interact(
    app: &mut FaderApp,
    ui: &egui::Ui,
    response: &egui::Response,
    grid: Grid,
    keys_left: f32,
    total_ticks: u32,
) {
    let (pattern, channel) = (app.view.pattern, app.view.selected);
    let pointer = ui.input(|i| i.pointer.interact_pos());
    let press = ui.input(|i| i.pointer.press_origin());
    let on_keys = |point: Pos2| point.x < keys_left + KEYS_WIDTH;
    let Some(notes) = app
        .project
        .patterns
        .get_mut(pattern)
        .map(|p| p.notes_mut(channel))
    else {
        return;
    };
    let state = &mut app.piano;
    let new_len = if state.last_len == 0 {
        TICKS_PER_STEP
    } else {
        state.last_len
    };
    let last_start = total_ticks.saturating_sub(TICKS_PER_STEP);
    let mut audition = None;
    // A drag started on another pattern or channel must not edit this one.
    if state
        .drag
        .as_ref()
        .is_some_and(|d| d.view != (pattern, channel))
    {
        state.drag = None;
    }

    if let Some(point) = response.hover_pos() {
        if matches!(grid.hit(notes, point), Some((_, true))) && !on_keys(point) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
    }
    if response.clicked() {
        if let Some(point) = pointer {
            let pitch = grid.pitch(point.y);
            if !on_keys(point) && grid.hit(notes, point).is_none() {
                notes.push(Note {
                    start: snap(grid.tick(point.x)).min(last_start),
                    len: new_len,
                    pitch,
                    vel: 100,
                });
            }
            audition = Some(pitch);
        }
    }
    if response.secondary_clicked() {
        if let Some((index, _)) = pointer
            .filter(|p| !on_keys(*p))
            .and_then(|p| grid.hit(notes, p))
        {
            notes.remove(index);
        }
    }
    if response.drag_started_by(PointerButton::Primary) {
        if let Some(point) = press.filter(|p| !on_keys(*p)) {
            state.drag = Some(match grid.hit(notes, point) {
                Some((index, resize)) => Drag {
                    view: (pattern, channel),
                    index,
                    resize,
                    grab: grid.tick(point.x) - notes[index].start as i64,
                },
                None => {
                    let pitch = grid.pitch(point.y);
                    notes.push(Note {
                        start: snap(grid.tick(point.x)).min(last_start),
                        len: new_len,
                        pitch,
                        vel: 100,
                    });
                    audition = Some(pitch);
                    Drag {
                        view: (pattern, channel),
                        index: notes.len() - 1,
                        resize: false,
                        grab: 0,
                    }
                }
            });
        }
    }
    if response.dragged_by(PointerButton::Primary) {
        if let (Some(drag), Some(point)) = (&state.drag, pointer) {
            if let Some(note) = notes.get_mut(drag.index) {
                if drag.resize {
                    let end = snap(grid.tick(point.x) + TICKS_PER_STEP as i64);
                    note.len = end.saturating_sub(note.start).max(TICKS_PER_STEP);
                } else {
                    note.start = snap(grid.tick(point.x) - drag.grab).min(last_start);
                    note.pitch = grid.pitch(point.y);
                }
            }
        }
    }
    if response.drag_stopped() {
        if let Some(note) = state.drag.take().and_then(|d| notes.get(d.index)) {
            state.last_len = note.len;
        }
    }
    if let Some(pitch) = audition {
        app.tap(channel, pitch);
    }
}

fn paint_grid(painter: &egui::Painter, clip: Rect, rect: Rect, grid: Grid, bars: u32) {
    for pitch in LOWEST..=HIGHEST {
        let top = grid.y(pitch);
        if top > clip.bottom() || top + KEY_HEIGHT < clip.top() {
            continue;
        }
        let row = Rect::from_min_max(
            pos2(grid.origin.x, top),
            pos2(rect.right(), top + KEY_HEIGHT),
        );
        painter.rect_filled(
            row,
            0.0,
            if widgets::is_black_key(pitch) {
                theme::ROW_DARK
            } else {
                theme::ROW_LIGHT
            },
        );
        if pitch % 12 == 0 {
            painter.hline(
                row.x_range(),
                row.bottom(),
                theme::stroke(1.0, theme::GRID_STRONG),
            );
        }
    }
    for step in 0..=bars * STEPS_PER_BAR {
        let x = grid.x(step * TICKS_PER_STEP);
        let stroke = if step % STEPS_PER_BAR == 0 {
            theme::stroke(1.5, theme::GRID_STRONG)
        } else if step % 4 == 0 {
            theme::stroke(1.0, theme::GRID_STRONG)
        } else {
            theme::stroke(1.0, theme::GRID)
        };
        painter.vline(x, rect.y_range(), stroke);
    }
}

/// The keyboard down the left edge; it stays in view when scrolled sideways.
fn paint_keys(painter: &egui::Painter, clip: Rect, left: f32, grid: Grid) {
    for pitch in LOWEST..=HIGHEST {
        let top = grid.y(pitch);
        if top > clip.bottom() || top + KEY_HEIGHT < clip.top() {
            continue;
        }
        let key = Rect::from_min_size(pos2(left, top), vec2(KEYS_WIDTH, KEY_HEIGHT));
        let black = widgets::is_black_key(pitch);
        painter.rect_filled(
            key,
            0.0,
            if black {
                theme::BLACK_KEY
            } else {
                theme::WHITE_KEY
            },
        );
        painter.rect_stroke(key, 0.0, theme::stroke(0.5, theme::GRID_STRONG));
        if pitch % 12 == 0 {
            painter.text(
                key.right_center() - vec2(4.0, 0.0),
                Align2::RIGHT_CENTER,
                widgets::note_name(pitch),
                FontId::proportional(10.0),
                theme::BLACK_KEY,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRID: Grid = Grid {
        origin: pos2(100.0, 50.0),
    };

    #[test]
    fn snap_floors_to_the_step_and_never_goes_negative() {
        assert_eq!(snap(0), 0);
        assert_eq!(snap(TICKS_PER_STEP as i64 + 5), TICKS_PER_STEP);
        assert_eq!(snap(-40), 0);
    }

    #[test]
    fn grid_maps_positions_to_ticks_and_pitches_and_back() {
        assert_eq!(
            GRID.tick(GRID.x(3 * TICKS_PER_STEP) + 0.5),
            3 * TICKS_PER_STEP as i64
        );
        assert_eq!(GRID.pitch(GRID.y(60) + 1.0), 60);
        assert_eq!(GRID.pitch(-1000.0), HIGHEST);
        assert_eq!(GRID.pitch(100_000.0), LOWEST);
    }

    #[test]
    fn hit_finds_the_note_and_its_resize_grip() {
        let notes = [Note {
            start: 0,
            len: 2 * TICKS_PER_STEP,
            pitch: 60,
            vel: 100,
        }];
        let y = GRID.y(60) + KEY_HEIGHT / 2.0;
        assert_eq!(GRID.hit(&notes, pos2(GRID.x(0) + 5.0, y)), Some((0, false)));
        assert_eq!(
            GRID.hit(&notes, pos2(GRID.x(2 * TICKS_PER_STEP) - 2.0, y)),
            Some((0, true))
        );
        assert_eq!(GRID.hit(&notes, pos2(GRID.x(3 * TICKS_PER_STEP), y)), None);
        assert_eq!(
            GRID.hit(&notes, pos2(GRID.x(0) + 5.0, GRID.y(62) + 2.0)),
            None
        );
    }
}
