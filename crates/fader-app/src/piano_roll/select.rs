//! The piano roll's select tool: box-select or click notes, drag the
//! selection to move it, and copy, cut, paste or delete it.

use super::{snap, Grid, PianoState, Tool, KEYS_WIDTH};
use crate::app::FaderApp;
use crate::theme;
use eframe::egui::{self, PointerButton, Pos2, Rect};
use fader_core::groove::Ramp;
use fader_core::note_edit;
use fader_core::Note;

/// Text put on the system clipboard when notes are copied. Fader keeps the
/// notes itself; this only makes the desktop deliver Ctrl+V to Fader.
const CLIPBOARD_MARKER: &str = "Fader notes";

/// A drag in progress with the select tool.
pub(super) enum SelectDrag {
    /// Drawing a selection box from one corner to the other.
    Area { from: Pos2, to: Pos2, add: bool },
    /// Moving the selection; positions are from where the drag began.
    Move {
        tick: i64,
        pitch: i32,
        notes: Vec<Note>,
        selected: Vec<Note>,
    },
}

impl PianoState {
    /// Forgets the selection if the piano roll now shows another channel or
    /// pattern, and drops selected notes that no longer exist.
    fn follow_view(&mut self, view: (usize, usize), notes: &[Note]) {
        if self.select_view != view {
            self.select_view = view;
            self.selected.clear();
            self.select_drag = None;
            self.paste_at = None;
        }
        self.selected.retain(|n| notes.contains(n));
    }

    pub fn is_selected(&self, note: &Note) -> bool {
        self.selected.contains(note)
    }

    pub fn has_selection(&self) -> bool {
        !self.selected.is_empty()
    }

    pub fn can_paste(&self) -> bool {
        !self.clipboard.is_empty()
    }
}

/// The notes of the channel and pattern on show, for editing.
fn notes_on_show(app: &mut FaderApp) -> Option<&mut Vec<Note>> {
    let (pattern, channel) = (app.view.pattern, app.view.selected);
    app.project
        .patterns
        .get_mut(pattern)
        .map(|p| p.notes_mut(channel))
}

fn last_tick(app: &FaderApp) -> u32 {
    app.project.pattern_ticks(app.view.pattern)
}

/// Handles the mouse over the notes while the select tool is chosen.
pub(super) fn interact(
    app: &mut FaderApp,
    ui: &egui::Ui,
    response: &egui::Response,
    grid: Grid,
    keys_left: f32,
) {
    let view = (app.view.pattern, app.view.selected);
    let total = last_tick(app);
    let pointer = ui.input(|i| i.pointer.interact_pos());
    let press = ui.input(|i| i.pointer.press_origin());
    let shift = ui.input(|i| i.modifiers.shift);
    let on_keys = |point: Pos2| point.x < keys_left + KEYS_WIDTH;
    let key = app.project.key;
    // Borrow just the notes, so the piano state can change alongside.
    let Some(notes) = app
        .project
        .patterns
        .get_mut(view.0)
        .map(|p| p.notes_mut(view.1))
    else {
        return;
    };
    let state = &mut app.piano;
    state.follow_view(view, notes);
    let unit = i64::from(state.unit());
    let mut audition = None;

    if response.clicked() {
        if let Some(point) = pointer.filter(|p| !on_keys(*p)) {
            match grid.hit(notes, point) {
                Some((index, _)) => {
                    let note = notes[index].clone();
                    if shift && state.is_selected(&note) {
                        state.selected.retain(|n| *n != note);
                    } else if shift {
                        state.selected.push(note.clone());
                    } else {
                        state.selected = vec![note.clone()];
                    }
                    audition = Some(note.pitch);
                }
                None => {
                    state.selected.clear();
                    state.paste_at = Some(snap(grid.tick(point.x), state.unit()));
                }
            }
        }
    }
    if response.secondary_clicked() {
        if let Some((index, _)) = pointer
            .filter(|p| !on_keys(*p))
            .and_then(|p| grid.hit(notes, p))
        {
            let gone = notes.remove(index);
            state.selected.retain(|n| *n != gone);
        }
    }
    if response.drag_started_by(PointerButton::Primary) {
        if let Some(point) = press.filter(|p| !on_keys(*p)) {
            state.select_drag = Some(match grid.hit(notes, point) {
                Some((index, _)) => {
                    let note = notes[index].clone();
                    if !state.is_selected(&note) {
                        if !shift {
                            state.selected.clear();
                        }
                        state.selected.push(note);
                    }
                    SelectDrag::Move {
                        tick: grid.tick(point.x),
                        pitch: i32::from(grid.pitch(point.y)),
                        notes: notes.clone(),
                        selected: state.selected.clone(),
                    }
                }
                None => SelectDrag::Area {
                    from: point,
                    to: point,
                    add: shift,
                },
            });
        }
    }
    if response.dragged_by(PointerButton::Primary) {
        if let Some(point) = pointer {
            match &mut state.select_drag {
                Some(SelectDrag::Area { to, .. }) => *to = point,
                Some(SelectDrag::Move {
                    tick,
                    pitch,
                    notes: before,
                    selected,
                }) => {
                    // Whole snap steps, rounded, so small wobbles do nothing.
                    let raw = grid.tick(point.x) - *tick;
                    let ticks = (raw as f64 / unit as f64).round() as i64 * unit;
                    let to = grid.pitch(point.y);
                    let (mut all, mut moved) = if state.lock {
                        // Along the key, so that chords stay in it.
                        note_edit::moved(before, selected, ticks, 0, total)
                    } else {
                        let semitones = i32::from(to) - *pitch;
                        note_edit::moved(before, selected, ticks, semitones, total)
                    };
                    if state.lock {
                        let steps = key.steps_between(*pitch as u8, to);
                        all = note_edit::without(before, selected);
                        key.shift(&mut moved, steps);
                        all.extend(moved.iter().cloned());
                    }
                    *notes = all;
                    state.selected = moved;
                }
                None => {}
            }
        }
    }
    if response.drag_stopped() {
        if let Some(SelectDrag::Area { from, to, add }) = state.select_drag.take() {
            let area = Rect::from_two_pos(from, to);
            let ticks = grid.tick(area.left()).max(0) as u32..grid.tick(area.right()).max(0) as u32;
            let pitches = grid.pitch(area.bottom())..=grid.pitch(area.top());
            let picked = note_edit::in_box(notes, ticks, pitches);
            if add {
                let fresh: Vec<Note> = picked
                    .into_iter()
                    .filter(|n| !state.selected.contains(n))
                    .collect();
                state.selected.extend(fresh);
            } else {
                state.selected = picked;
            }
        }
    }
    if let Some(pitch) = audition {
        app.tap(view.1, pitch);
    }
}

/// Draws the selection box while dragging and the paste position.
pub(super) fn paint(painter: &egui::Painter, state: &PianoState, grid: Grid, rect: Rect) {
    if let Some(SelectDrag::Area { from, to, .. }) = &state.select_drag {
        let area = Rect::from_two_pos(*from, *to);
        painter.rect_filled(area, 0.0, theme::ACCENT.gamma_multiply(0.15));
        painter.rect_stroke(area, 0.0, theme::stroke(1.0, theme::ACCENT));
    }
    if let Some(at) = state.paste_at {
        let x = grid.x(at);
        painter.vline(
            x,
            rect.y_range(),
            theme::stroke(1.0, theme::ACCENT.gamma_multiply(0.7)),
        );
    }
}

/// Copies the selected notes. Returns how many.
pub fn copy(app: &mut FaderApp, ctx: &egui::Context) -> usize {
    let state = &mut app.piano;
    if state.selected.is_empty() {
        return 0;
    }
    state.clipboard = note_edit::to_clipboard(&state.selected);
    let end = state
        .selected
        .iter()
        .map(|n| n.start.saturating_add(n.len))
        .max()
        .unwrap_or(0);
    // Paste lands straight after the copied notes unless a spot is clicked.
    state.paste_at = Some(end);
    ctx.copy_text(CLIPBOARD_MARKER.to_string());
    let count = state.clipboard.len();
    app.view.status = format!("Copied {count} notes. Ctrl+V pastes them at the orange line.");
    count
}

/// Removes the selected notes from the pattern.
pub fn delete(app: &mut FaderApp) {
    let selected = std::mem::take(&mut app.piano.selected);
    if selected.is_empty() {
        return;
    }
    if let Some(notes) = notes_on_show(app) {
        *notes = note_edit::without(notes, &selected);
    }
}

/// Moves the selected notes, or all of them, to the nearest in the key.
pub(super) fn fit_to_key(app: &mut FaderApp) {
    let key = app.project.key;
    let mut picked = std::mem::take(&mut app.piano.selected);
    let Some(notes) = notes_on_show(app) else {
        return;
    };
    picked.retain(|n| notes.contains(n));
    if picked.is_empty() {
        return key.snap(notes);
    }
    let mut all = note_edit::without(notes, &picked);
    key.snap(&mut picked);
    all.extend(picked.iter().cloned());
    *notes = all;
    app.piano.selected = picked;
}

/// Cuts the selected notes into repeats the snap size long, selecting them.
pub fn chop(app: &mut FaderApp) {
    let unit = app.piano.unit();
    let picked = app.piano.selected.clone();
    if picked.is_empty() {
        return;
    }
    let Some(notes) = notes_on_show(app) else {
        return;
    };
    let (all, pieces) = fader_core::groove::chopped(notes, &picked, unit, Ramp::Flat);
    if all.len() > fader_core::MAX_NOTES_PER_CHANNEL {
        app.view.status = "That chop makes too many notes: pick a coarser snap".to_string();
        return;
    }
    *notes = all;
    app.piano.selected = pieces;
}

pub fn cut(app: &mut FaderApp, ctx: &egui::Context) {
    let start = app.piano.selected.iter().map(|n| n.start).min();
    if copy(app, ctx) > 0 {
        delete(app);
        app.piano.paste_at = start;
    }
}

/// Pastes the copied notes at the paste position, selecting them.
pub fn paste(app: &mut FaderApp) {
    let view = (app.view.pattern, app.view.selected);
    let total = last_tick(app);
    let clip = app.piano.clipboard.clone();
    if clip.is_empty() {
        return;
    }
    let at = app.piano.paste_at.unwrap_or(0).min(total.saturating_sub(1));
    let Some(notes) = notes_on_show(app) else {
        return;
    };
    let (all, added) = note_edit::pasted(notes, &clip, at, total);
    *notes = all;
    let state = &mut app.piano;
    state.select_view = view;
    state.selected = added;
    state.paste_at = Some(at.saturating_add(note_edit::clipboard_length(&clip)));
    state.tool = Tool::Select;
}

pub fn select_all(app: &mut FaderApp) {
    let view = (app.view.pattern, app.view.selected);
    let all = notes_on_show(app).map(|n| n.clone()).unwrap_or_default();
    let state = &mut app.piano;
    state.select_view = view;
    state.selected = all;
    state.tool = Tool::Select;
}
