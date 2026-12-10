//! The playlist: patterns arranged on tracks along a bar timeline.
//! Click to place the current pattern, drag to move a clip, right-click to
//! delete, click the ruler to move the playhead.

use crate::app::FaderApp;
use crate::{theme, widgets};
use eframe::egui::{self, pos2, vec2, Align2, FontId, PointerButton, Pos2, Rect, RichText, Sense};
use fader_core::{Clip, Project, PLAYLIST_TRACKS, TICKS_PER_BAR};
use fader_engine::Command;
use std::sync::atomic::Ordering;

const TRACK_HEIGHT: f32 = 34.0;
const BAR_WIDTH: f32 = 44.0;
const LABEL_WIDTH: f32 = 70.0;
const RULER_HEIGHT: f32 = 20.0;
const MIN_BARS: u32 = 64;
/// Empty bars kept after the end of the song, to build into.
const SPARE_BARS: u32 = 16;

#[derive(Default)]
pub struct PlaylistState {
    /// Index of the clip being dragged and the bar offset it was grabbed at.
    drag: Option<(usize, i64)>,
}

#[derive(Clone, Copy)]
struct Grid {
    origin: Pos2,
}

impl Grid {
    fn bar(self, x: f32) -> i64 {
        ((x - self.origin.x) / BAR_WIDTH).floor() as i64
    }

    fn track(self, y: f32) -> usize {
        (((y - self.origin.y) / TRACK_HEIGHT).floor().max(0.0) as usize).min(PLAYLIST_TRACKS - 1)
    }

    fn clip_rect(self, project: &Project, clip: &Clip) -> Rect {
        let bars = project.pattern_ticks(clip.pattern) / TICKS_PER_BAR;
        let min = pos2(
            self.origin.x + clip.bar as f32 * BAR_WIDTH,
            self.origin.y + clip.track as f32 * TRACK_HEIGHT,
        );
        Rect::from_min_size(min, vec2(bars as f32 * BAR_WIDTH, TRACK_HEIGHT)).shrink(1.0)
    }

    fn hit(self, project: &Project, point: Pos2) -> Option<usize> {
        project
            .clips
            .iter()
            .rposition(|clip| self.clip_rect(project, clip).contains(point))
    }
}

pub fn show(app: &mut FaderApp, ctx: &egui::Context) {
    egui::CentralPanel::default().show(ctx, |ui| {
        let pattern = app
            .project
            .patterns
            .get(app.view.pattern)
            .map_or("", |p| p.name.as_str());
        let hint = format!(
            "PLAYLIST · click to place \"{pattern}\" · drag to move · right-click to delete"
        );
        ui.label(RichText::new(hint).color(theme::TEXT_DIM).small());
        egui::ScrollArea::both()
            .auto_shrink([false, false])
            .show(ui, |ui| canvas(app, ui));
    });
}

fn canvas(app: &mut FaderApp, ui: &mut egui::Ui) {
    let bars = (app.project.song_ticks() / TICKS_PER_BAR + SPARE_BARS).max(MIN_BARS);
    let size = vec2(
        LABEL_WIDTH + bars as f32 * BAR_WIDTH,
        RULER_HEIGHT + PLAYLIST_TRACKS as f32 * TRACK_HEIGHT,
    );
    let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let grid = Grid {
        origin: pos2(rect.left() + LABEL_WIDTH, rect.top() + RULER_HEIGHT),
    };
    interact(app, ui, &response, grid);

    let painter = ui.painter_at(rect);
    for track in 0..PLAYLIST_TRACKS {
        let top = grid.origin.y + track as f32 * TRACK_HEIGHT;
        let row = Rect::from_min_max(
            pos2(rect.left(), top),
            pos2(rect.right(), top + TRACK_HEIGHT),
        );
        painter.rect_filled(
            row,
            0.0,
            if track % 2 == 0 {
                theme::ROW_LIGHT
            } else {
                theme::ROW_DARK
            },
        );
        let label = format!("Track {}", track + 1);
        painter.text(
            row.left_center() + vec2(6.0, 0.0),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(11.0),
            theme::TEXT_DIM,
        );
    }
    for bar in 0..=bars {
        let x = grid.origin.x + bar as f32 * BAR_WIDTH;
        let strong = bar % 4 == 0;
        painter.vline(
            x,
            rect.y_range(),
            theme::stroke(
                1.0,
                if strong {
                    theme::GRID_STRONG
                } else {
                    theme::GRID
                },
            ),
        );
        if strong {
            let at = pos2(x + 3.0, rect.top() + RULER_HEIGHT / 2.0);
            painter.text(
                at,
                Align2::LEFT_CENTER,
                (bar + 1).to_string(),
                FontId::proportional(10.0),
                theme::TEXT_DIM,
            );
        }
    }
    for clip in &app.project.clips {
        let clip_rect = grid.clip_rect(&app.project, clip);
        if !ui.is_rect_visible(clip_rect) {
            continue;
        }
        painter.rect_filled(clip_rect, 3.0, widgets::pattern_colour(clip.pattern));
        let name = app
            .project
            .patterns
            .get(clip.pattern)
            .map_or("", |p| p.name.as_str());
        painter.with_clip_rect(clip_rect).text(
            clip_rect.left_top() + vec2(4.0, 3.0),
            Align2::LEFT_TOP,
            name,
            FontId::proportional(11.0),
            theme::GRID_STRONG,
        );
    }
    if app.is_playing() && app.view.song_mode {
        let tick = app.shared.tick.load(Ordering::Relaxed);
        let x = grid.origin.x + tick as f32 / TICKS_PER_BAR as f32 * BAR_WIDTH;
        painter.vline(x, rect.y_range(), theme::stroke(1.5, theme::PLAYHEAD));
    }
}

fn interact(app: &mut FaderApp, ui: &egui::Ui, response: &egui::Response, grid: Grid) {
    let pointer = ui.input(|i| i.pointer.interact_pos());
    let press = ui.input(|i| i.pointer.press_origin());
    let in_grid = |point: &Pos2| point.x >= grid.origin.x;
    if response.clicked() {
        if let Some(point) = pointer.filter(in_grid) {
            let bar = grid.bar(point.x).max(0) as u32;
            if point.y < grid.origin.y {
                app.send(Command::Seek(bar * TICKS_PER_BAR));
            } else if let Some(index) = grid.hit(&app.project, point) {
                app.view.pattern = app.project.clips[index].pattern;
            } else {
                app.project.clips.push(Clip {
                    pattern: app.view.pattern,
                    track: grid.track(point.y),
                    bar,
                });
            }
        }
    }
    if response.secondary_clicked() {
        if let Some(index) = pointer.and_then(|p| grid.hit(&app.project, p)) {
            app.project.clips.remove(index);
        }
    }
    if response.drag_started_by(PointerButton::Primary) {
        app.playlist.drag = press.filter(in_grid).and_then(|point| {
            let index = grid.hit(&app.project, point)?;
            Some((
                index,
                grid.bar(point.x) - app.project.clips[index].bar as i64,
            ))
        });
    }
    if response.dragged_by(PointerButton::Primary) {
        if let (Some((index, grab)), Some(point)) = (app.playlist.drag, pointer) {
            if let Some(clip) = app.project.clips.get_mut(index) {
                clip.bar = (grid.bar(point.x) - grab).max(0) as u32;
                clip.track = grid.track(point.y);
            }
        }
    }
    if response.drag_stopped() {
        app.playlist.drag = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRID: Grid = Grid {
        origin: pos2(70.0, 20.0),
    };

    #[test]
    fn grid_maps_points_to_bars_and_tracks() {
        assert_eq!(GRID.bar(70.0 + BAR_WIDTH * 2.5), 2);
        assert_eq!(GRID.track(20.0 + TRACK_HEIGHT * 1.5), 1);
        assert_eq!(GRID.track(-500.0), 0);
        assert_eq!(GRID.track(50_000.0), PLAYLIST_TRACKS - 1);
    }

    #[test]
    fn hit_picks_the_clip_under_the_point() {
        let mut project = Project::new();
        project.clips.push(Clip {
            pattern: 0,
            track: 1,
            bar: 2,
        });
        let inside = pos2(70.0 + BAR_WIDTH * 2.5, 20.0 + TRACK_HEIGHT * 1.5);
        assert_eq!(GRID.hit(&project, inside), Some(0));
        assert_eq!(GRID.hit(&project, inside + vec2(BAR_WIDTH, 0.0)), None);
        assert_eq!(GRID.hit(&project, inside + vec2(0.0, TRACK_HEIGHT)), None);
    }
}
