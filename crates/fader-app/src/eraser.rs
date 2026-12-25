//! Erasing with the mouse: hold Ctrl and drag across things to delete them.
//! The piano roll and the playlist share it.

use eframe::egui::{self, Pos2, Rect};

/// How far apart the points checked along a stroke are, smaller than any note
/// is tall, so a quick sweep misses none.
const STROKE_STEP: f32 = 2.0;

/// The stroke in progress, if any. It lasts until the button is let go, even
/// if Ctrl is let go first, so the end of it never paints.
#[derive(Default)]
pub struct Eraser(Option<Stroke>);

struct Stroke {
    /// What was on show when it began, so it never erases something else.
    view: (usize, usize),
    last: Pos2,
}

/// What the mouse crossed since the frame before.
pub struct Line {
    from: Pos2,
    to: Pos2,
    /// The part of the window that can be erased in.
    area: Rect,
}

impl Eraser {
    /// Follows the mouse. While this returns a line the eraser has the mouse,
    /// and the tools must leave it alone.
    pub fn follow(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        area: Rect,
        view: (usize, usize),
    ) -> Option<Line> {
        let (ctrl, pressed, down, pointer, origin) = ui.input(|i| {
            (
                i.modifiers.command,
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.pointer.interact_pos(),
                i.pointer.press_origin(),
            )
        });
        if ctrl && response.hover_pos().is_some_and(|p| area.contains(p)) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        let ours = response.is_pointer_button_down_on() || response.clicked();
        if ctrl && pressed && ours {
            let start = origin.or(pointer).filter(|p| area.contains(*p));
            self.0 = start.map(|last| Stroke { view, last });
        }
        let stroke = self.0.take()?;
        let to = pointer.unwrap_or(stroke.last);
        let same = stroke.view == view;
        let line = Line {
            from: stroke.last,
            to,
            area: if same { area } else { Rect::NOTHING },
        };
        self.0 = down.then_some(Stroke { last: to, ..stroke });
        Some(line)
    }
}

impl Line {
    /// Whether it passes over something, where that can be seen.
    pub fn crosses(&self, rect: Rect) -> bool {
        let steps = (self.from.distance(self.to) / STROKE_STEP).ceil().max(1.0) as usize;
        (0..=steps)
            .map(|i| self.from.lerp(self.to, i as f32 / steps as f32))
            .any(|p| self.area.contains(p) && rect.contains(p))
    }

    #[cfg(test)]
    pub fn new(from: Pos2, to: Pos2) -> Self {
        Self {
            from,
            to,
            area: Rect::EVERYTHING,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{pos2, vec2};

    #[test]
    fn a_line_crosses_what_it_jumps_over_but_only_in_sight() {
        let thing = Rect::from_min_size(pos2(50.0, 0.0), vec2(4.0, 12.0));
        let mut line = Line::new(pos2(0.0, 6.0), pos2(400.0, 6.0));
        assert!(line.crosses(thing));
        assert!(!line.crosses(thing.translate(vec2(0.0, 12.0))));
        line.area.max.x = 40.0;
        assert!(!line.crosses(thing), "scrolled out of sight");
        let click = Line::new(pos2(52.0, 6.0), pos2(52.0, 6.0));
        assert!(click.crosses(thing));
    }
}
