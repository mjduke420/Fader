//! Automation clips on the playlist. Drag a clip's title to move it and its
//! right end to stretch it; click or drag in the body to add a point, drag a
//! point to shape the curve, right-click a point to delete it. Right-clicking
//! the clip itself opens the playlist's menu.

use crate::app::FaderApp;
use crate::playlist::Grid;
use crate::{theme, widgets};
use eframe::egui::{self, pos2, vec2, Align2, Color32, PointerButton, Pos2, Rect};
use fader_core::{AutomationClip, Project};

/// Height of the title strip along the top of a clip.
const HEADER: f32 = 11.0;
const POINT_RADIUS: f32 = 3.5;
/// How close the pointer must be to a point to grab it.
const GRAB: f32 = 7.0;
/// Width of the stretch handle at the right end of the title.
const EDGE: f32 = 6.0;
const LAST_BAR: i64 = 9_999;
const TITLE_TEXT: Color32 = Color32::from_gray(20);

/// What the pointer is dragging.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drag {
    /// A whole clip, grabbed this many bars from its start.
    Move {
        clip: usize,
        grab: i64,
    },
    Resize {
        clip: usize,
    },
    Point {
        clip: usize,
        point: usize,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    Point(usize, usize),
    Edge(usize),
    Header(usize),
    Body(usize),
}

pub fn clip_rect(grid: Grid, clip: &AutomationClip) -> Rect {
    let min = pos2(
        grid.origin.x + clip.bar as f32 * grid.bar_width,
        grid.origin.y + clip.track as f32 * grid.track_height,
    );
    Rect::from_min_size(
        min,
        vec2(clip.bars as f32 * grid.bar_width, grid.track_height),
    )
    .shrink(1.0)
}

/// The part of a clip the curve is drawn in: bottom is 0, top is 1.
fn curve_area(rect: Rect) -> Rect {
    Rect::from_min_max(
        pos2(rect.left(), rect.top() + HEADER + POINT_RADIUS),
        pos2(rect.right(), rect.bottom() - POINT_RADIUS),
    )
}

fn point_pos(rect: Rect, clip: &AutomationClip, tick: u32, value: f32) -> Pos2 {
    let area = curve_area(rect);
    pos2(
        area.left() + tick as f32 / clip.ticks() as f32 * area.width(),
        area.bottom() - value * area.height(),
    )
}

/// The tick and value a place on the screen stands for.
fn curve_at(rect: Rect, clip: &AutomationClip, at: Pos2) -> (u32, f32) {
    let area = curve_area(rect);
    let along = ((at.x - area.left()) / area.width()).clamp(0.0, 1.0);
    let value = ((area.bottom() - at.y) / area.height()).clamp(0.0, 1.0);
    ((along * clip.ticks() as f32).round() as u32, value)
}

fn hit(project: &Project, grid: Grid, at: Pos2) -> Option<Hit> {
    project
        .automation
        .iter()
        .enumerate()
        .rev()
        .find_map(|(index, clip)| {
            let rect = clip_rect(grid, clip);
            if !rect.contains(at) {
                return None;
            }
            let near = |p: &fader_core::AutoPoint| {
                point_pos(rect, clip, p.tick, p.value).distance(at) <= GRAB
            };
            if let Some(point) = clip.points.iter().position(near) {
                return Some(Hit::Point(index, point));
            }
            Some(if at.y >= rect.top() + HEADER {
                Hit::Body(index)
            } else if at.x >= rect.right() - EDGE {
                Hit::Edge(index)
            } else {
                Hit::Header(index)
            })
        })
}

/// Draws every automation clip in the colour of the channel it controls.
pub fn draw(ui: &egui::Ui, painter: &egui::Painter, project: &Project, grid: Grid) {
    for clip in &project.automation {
        let rect = clip_rect(grid, clip);
        if !ui.is_rect_visible(rect) {
            continue;
        }
        let colour = clip
            .target
            .channel()
            .map_or(theme::ACCENT, |c| widgets::channel_colour(project, c));
        painter.rect_filled(rect, crate::theme::ROUNDING, colour.gamma_multiply(0.3));
        let header = Rect::from_min_max(rect.min, pos2(rect.right(), rect.top() + HEADER));
        painter.rect_filled(header, crate::theme::ROUNDING, colour);
        painter.with_clip_rect(header).text(
            header.left_center() + vec2(4.0, 0.0),
            Align2::LEFT_CENTER,
            project.auto_label(clip.target),
            crate::theme::font(crate::theme::SMALL),
            TITLE_TEXT,
        );
        let points: Vec<Pos2> = clip
            .points
            .iter()
            .map(|p| point_pos(rect, clip, p.tick, p.value))
            .collect();
        let (Some(first), Some(last)) = (points.first(), points.last()) else {
            continue;
        };
        // The curve holds its first and last values out to the clip's ends.
        let mut line = vec![pos2(rect.left(), first.y)];
        line.extend(&points);
        line.push(pos2(rect.right(), last.y));
        painter.add(egui::Shape::line(line, theme::stroke(1.5, colour)));
        for point in points {
            painter.circle_filled(point, POINT_RADIUS, Color32::WHITE);
        }
    }
}

/// Handles the pointer for automation clips. Returns true when it was used
/// here, so the playlist leaves it alone.
pub fn interact(app: &mut FaderApp, ui: &egui::Ui, response: &egui::Response, grid: Grid) -> bool {
    let pointer = ui.input(|i| i.pointer.interact_pos());
    let press = ui.input(|i| i.pointer.press_origin());
    if response.drag_started_by(PointerButton::Primary) {
        app.playlist.auto_drag = press.and_then(|at| start_drag(&mut app.project, grid, at));
    }
    if let (Some(drag), Some(at)) = (app.playlist.auto_drag, pointer) {
        apply_drag(&mut app.project, grid, drag, at);
    }
    if response.drag_stopped() {
        return app.playlist.auto_drag.take().is_some();
    }
    if app.playlist.auto_drag.is_some() {
        return true;
    }
    let Some((at, found)) = pointer.and_then(|at| Some((at, hit(&app.project, grid, at)?))) else {
        return false;
    };
    if response.clicked() {
        if let Hit::Body(clip) = found {
            add_point(&mut app.project, grid, clip, at);
        }
    }
    if response.secondary_clicked() {
        let Hit::Point(clip, point) = found else {
            return false;
        };
        remove_point(&mut app.project, clip, point);
    }
    response.clicked() || response.secondary_clicked()
}

/// The automation clip under a place on the screen.
pub fn clip_at(project: &Project, grid: Grid, at: Pos2) -> Option<usize> {
    hit(project, grid, at).map(|found| match found {
        Hit::Point(clip, _) | Hit::Edge(clip) | Hit::Header(clip) | Hit::Body(clip) => clip,
    })
}

fn start_drag(project: &mut Project, grid: Grid, at: Pos2) -> Option<Drag> {
    Some(match hit(project, grid, at)? {
        Hit::Point(clip, point) => Drag::Point { clip, point },
        Hit::Edge(clip) => Drag::Resize { clip },
        Hit::Header(clip) => Drag::Move {
            clip,
            grab: grid.bar(at.x) - i64::from(project.automation[clip].bar),
        },
        Hit::Body(clip) => Drag::Point {
            clip,
            point: add_point(project, grid, clip, at)?,
        },
    })
}

fn add_point(project: &mut Project, grid: Grid, clip: usize, at: Pos2) -> Option<usize> {
    let clip = project.automation.get_mut(clip)?;
    let (tick, value) = curve_at(clip_rect(grid, clip), clip, at);
    clip.add_point(tick, value)
}

fn apply_drag(project: &mut Project, grid: Grid, drag: Drag, at: Pos2) {
    let (Drag::Move { clip: index, .. }
    | Drag::Resize { clip: index }
    | Drag::Point { clip: index, .. }) = drag;
    let Some(clip) = project.automation.get_mut(index) else {
        return;
    };
    match drag {
        Drag::Move { grab, .. } => {
            clip.bar = (grid.bar(at.x) - grab).clamp(0, LAST_BAR) as u32;
            clip.track = grid.track(at.y);
        }
        Drag::Resize { .. } => {
            let bars = grid.bar(at.x) + 1 - i64::from(clip.bar);
            clip.resize(bars.clamp(1, LAST_BAR) as u32);
        }
        Drag::Point { point, .. } => {
            let (tick, value) = curve_at(clip_rect(grid, clip), clip, at);
            clip.move_point(point, tick, value);
        }
    }
}

/// Removes a point from a curve; its last point stays.
fn remove_point(project: &mut Project, clip: usize, point: usize) {
    if let Some(clip) = project.automation.get_mut(clip) {
        if clip.points.len() > 1 && point < clip.points.len() {
            clip.points.remove(point);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::playlist::{BAR_WIDTH, TRACK_HEIGHT};
    use fader_core::{AutoTarget, Channel, TICKS_PER_BAR};

    const GRID: Grid = Grid {
        origin: pos2(70.0, 20.0),
        bar_width: BAR_WIDTH,
        track_height: TRACK_HEIGHT,
    };

    fn project() -> Project {
        let mut project = Project::new();
        project.add_channel(Channel::sampler("Kick", None));
        project.automate(AutoTarget::ChannelVolume(0));
        project
    }

    #[test]
    fn a_point_on_screen_maps_back_to_its_tick_and_value() {
        let project = project();
        let clip = &project.automation[0];
        let rect = clip_rect(GRID, clip);
        let at = point_pos(rect, clip, TICKS_PER_BAR, 0.25);
        let (tick, value) = curve_at(rect, clip, at);
        assert_eq!(tick, TICKS_PER_BAR);
        assert!((value - 0.25).abs() < 1e-3);
    }

    #[test]
    fn hit_tells_points_title_edge_and_body_apart() {
        let project = project();
        let clip = &project.automation[0];
        let rect = clip_rect(GRID, clip);
        let first = point_pos(rect, clip, 0, clip.points[0].value);
        assert_eq!(hit(&project, GRID, first), Some(Hit::Point(0, 0)));
        let title = pos2(rect.left() + 30.0, rect.top() + 3.0);
        assert_eq!(hit(&project, GRID, title), Some(Hit::Header(0)));
        let edge = pos2(rect.right() - 2.0, rect.top() + 3.0);
        assert_eq!(hit(&project, GRID, edge), Some(Hit::Edge(0)));
        let body = pos2(rect.center().x, rect.bottom() - 4.0);
        assert_eq!(hit(&project, GRID, body), Some(Hit::Body(0)));
        assert_eq!(hit(&project, GRID, rect.max + vec2(5.0, 5.0)), None);
    }

    #[test]
    fn dragging_moves_stretches_and_shapes_a_clip() {
        let mut project = project();
        let body = clip_rect(GRID, &project.automation[0]).center() + vec2(0.0, 6.0);
        let drag = start_drag(&mut project, GRID, body).unwrap();
        assert_eq!(drag, Drag::Point { clip: 0, point: 1 });
        assert_eq!(project.automation[0].points.len(), 3);
        let to = pos2(
            GRID.origin.x + BAR_WIDTH * 6.5,
            GRID.origin.y + TRACK_HEIGHT * 2.5,
        );
        apply_drag(&mut project, GRID, Drag::Move { clip: 0, grab: 1 }, to);
        assert_eq!(
            (project.automation[0].bar, project.automation[0].track),
            (5, 2)
        );
        apply_drag(&mut project, GRID, Drag::Resize { clip: 0 }, to);
        assert_eq!(project.automation[0].bars, 2);
        let end = project.automation[0].ticks();
        assert!(project.automation[0].points.iter().all(|p| p.tick <= end));
    }

    #[test]
    fn right_click_removes_a_point_but_never_the_last() {
        let mut project = project();
        remove_point(&mut project, 0, 0);
        assert_eq!(project.automation[0].points.len(), 1);
        remove_point(&mut project, 0, 0);
        remove_point(&mut project, 0, 7);
        remove_point(&mut project, 3, 0);
        assert_eq!(project.automation[0].points.len(), 1);
        let rect = clip_rect(GRID, &project.automation[0]);
        assert_eq!(clip_at(&project, GRID, rect.center()), Some(0));
    }
}
