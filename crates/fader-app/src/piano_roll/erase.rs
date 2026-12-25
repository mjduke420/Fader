//! Deleting notes by dragging across them with Ctrl held, whichever tool is
//! chosen.

use super::{Grid, HIGHEST, KEYS_WIDTH, LOWEST};
use crate::app::FaderApp;
use crate::eraser::Line;
use eframe::egui;
use fader_core::Note;

/// Erases under the mouse. True while it has the mouse, so that the tools
/// leave it alone.
pub(super) fn interact(
    app: &mut FaderApp,
    ui: &egui::Ui,
    response: &egui::Response,
    grid: Grid,
    keys_left: f32,
) -> bool {
    let view = (app.view.pattern, app.view.selected);
    let mut area = ui.clip_rect();
    area.min.x = keys_left + KEYS_WIDTH;
    let Some(line) = app.piano.eraser.follow(ui, response, area, view) else {
        return false;
    };
    if let Some(pattern) = app.project.patterns.get_mut(view.0) {
        erase(pattern.notes_mut(view.1), grid, &line);
    }
    true
}

/// Deletes the notes a line crosses. Those too high or low to show stay.
fn erase(notes: &mut Vec<Note>, grid: Grid, line: &Line) {
    notes.retain(|n| !(LOWEST..=HIGHEST).contains(&n.pitch) || !line.crosses(grid.note_rect(n)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{pos2, Pos2};
    use fader_core::TICKS_PER_STEP;

    const GRID: Grid = Grid {
        origin: pos2(100.0, 50.0),
        step_width: 24.0,
    };

    /// A note on every step of a bar, on one pitch.
    fn row(pitch: u8) -> Vec<Note> {
        let note = |step| Note {
            start: step * TICKS_PER_STEP,
            len: TICKS_PER_STEP,
            pitch,
            vel: 100,
            pan: 0.0,
            slide: false,
        };
        (0..16).map(note).collect()
    }

    fn at(step: u32, pitch: u8) -> Pos2 {
        pos2(GRID.x(step * TICKS_PER_STEP) + 5.0, GRID.y(pitch) + 6.0)
    }

    #[test]
    fn a_quick_sweep_deletes_every_note_it_crosses_and_no_others() {
        let mut notes = [row(60), row(62)].concat();
        erase(&mut notes, GRID, &Line::new(at(2, 60), at(9, 60)));
        let left = |pitch| notes.iter().filter(|n| n.pitch == pitch).count();
        assert_eq!((left(60), left(62)), (8, 16));
        assert!(notes.iter().any(|n| n.start == TICKS_PER_STEP));
    }

    #[test]
    fn a_click_deletes_one_note_and_empty_space_none() {
        let mut notes = row(60);
        erase(&mut notes, GRID, &Line::new(at(3, 62), at(3, 62)));
        assert_eq!(notes.len(), 16);
        erase(&mut notes, GRID, &Line::new(at(3, 60), at(3, 60)));
        assert_eq!(notes.len(), 15);
    }
}
