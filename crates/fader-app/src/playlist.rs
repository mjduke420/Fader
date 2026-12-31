//! The playlist: patterns arranged on tracks along a bar timeline.
//! Click to place the current pattern, drag a sample in, drag to move a clip, right-click a
//! clip to rename, edit, split or delete it, right-click a track to name it, and
//! click the ruler to move the playhead. Clips take the colour of the rack
//! channel they play. Holding Ctrl and dragging across clips deletes them.

use crate::app::{edit_audio_menu, FaderApp};
use crate::eraser::{Eraser, Line};
use crate::{audio_clips, automation_clips, theme, widgets};
use eframe::egui::{self, pos2, vec2, Align2, Color32, PointerButton, Pos2, Rect, RichText, Sense};
use fader_core::{Clip, Project, PLAYLIST_TRACKS, TICKS_PER_BAR};
use fader_engine::Command;
use std::sync::atomic::Ordering;

/// The least a track is; on a tall window they share the height.
pub const TRACK_HEIGHT: f32 = 34.0;
const TALLEST_TRACK: f32 = 72.0;
const ZOOM: std::ops::RangeInclusive<f32> = 0.4..=4.0;
pub const BAR_WIDTH: f32 = 44.0;
const CLIP_TEXT: Color32 = Color32::from_gray(20);
const LABEL_WIDTH: f32 = 84.0;
const RULER_HEIGHT: f32 = 20.0;
const MIN_BARS: u32 = 64;
/// Empty bars kept after the end of the song, to build into.
const SPARE_BARS: u32 = 16;

/// Corner rounding of a clip.
const CLIP_ROUNDING: f32 = theme::ROUNDING;

impl Default for PlaylistState {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            drag: None,
            auto_drag: None,
            audio_drag: None,
            menu: None,
            painting: false,
            eraser: Eraser::default(),
        }
    }
}

pub struct PlaylistState {
    /// How far the time axis is stretched; 1 is the usual size.
    zoom: f32,
    /// Index of the clip being dragged and the bar offset it was grabbed at.
    drag: Option<(usize, i64)>,
    /// The automation clip or point being dragged.
    pub auto_drag: Option<automation_clips::Drag>,
    /// The recording being moved or trimmed.
    pub audio_drag: Option<audio_clips::Drag>,
    /// What the open right-click menu is about.
    menu: Option<Menu>,
    /// A drag that began on an empty spot, painting the current pattern.
    painting: bool,
    /// Deletes clips while dragging with Ctrl held.
    eraser: Eraser,
}

#[derive(Clone, Copy)]
enum Menu {
    Clip(usize),
    Automation(usize),
    /// A recording, and the tick clicked on.
    Audio(usize, u32),
    Track(usize),
}

/// Where the playlist's bars and tracks sit on screen.
#[derive(Clone, Copy)]
pub struct Grid {
    /// The top-left corner of bar 1 on track 1.
    pub origin: Pos2,
    pub bar_width: f32,
    pub track_height: f32,
}

impl Grid {
    pub fn bar(self, x: f32) -> i64 {
        ((x - self.origin.x) / self.bar_width).floor() as i64
    }

    pub fn track(self, y: f32) -> usize {
        (((y - self.origin.y) / self.track_height).floor().max(0.0) as usize)
            .min(PLAYLIST_TRACKS - 1)
    }

    fn clip_rect(self, project: &Project, clip: &Clip) -> Rect {
        let bars = project.pattern_ticks(clip.pattern) / TICKS_PER_BAR;
        let min = pos2(
            self.origin.x + clip.bar as f32 * self.bar_width,
            self.origin.y + clip.track as f32 * self.track_height,
        );
        Rect::from_min_size(min, vec2(bars as f32 * self.bar_width, self.track_height)).shrink(1.0)
    }

    fn hit(self, project: &Project, point: Pos2) -> Option<usize> {
        project
            .clips
            .iter()
            .rposition(|clip| self.clip_rect(project, clip).contains(point))
    }
}

/// The Arrange workspace: the playlist, as tall as the window.
pub fn show(app: &mut FaderApp, ctx: &egui::Context) {
    let frame = egui::Frame::none().fill(theme::PANEL).inner_margin(8.0);
    egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
        heading(app, ui);
        ui.add_space(2.0);
        let room = (ui.available_height() - RULER_HEIGHT) / PLAYLIST_TRACKS as f32;
        let track_height = room.clamp(TRACK_HEIGHT, TALLEST_TRACK);
        egui::ScrollArea::both()
            .id_salt("playlist")
            .auto_shrink([false, false])
            .show(ui, |ui| canvas(app, ui, track_height));
    });
}

/// What a click paints, the zoom, and how it all works for who asks.
fn heading(app: &mut FaderApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        let pattern = app.project.patterns.get(app.view.pattern);
        let name = pattern.map_or("", |p| p.name.as_str());
        ui.label(RichText::new("Painting").color(theme::TEXT_DIM));
        ui.label(RichText::new(name).size(theme::LARGE))
            .on_hover_text(
                "The pattern picked on the left. Click or drag across empty bars to paint it",
            );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new("How it works").color(theme::TEXT_DIM))
                .on_hover_text(
                    "Click or drag across empty bars to paint the pattern.\n\
                     Hold Ctrl and drag to delete.\n\
                     Drag a clip to move it, or a sample in from the left.\n\
                     Right-click a clip or a track for more.\n\
                     Click the ruler to move the playhead.\n\
                     Ctrl and the wheel zoom.",
                );
            ui.add_space(10.0);
            let zoom = &mut app.playlist.zoom;
            if ui.button("+").on_hover_text("Zoom in").clicked() {
                *zoom = (*zoom * 1.25).min(*ZOOM.end());
            }
            if ui.button("−").on_hover_text("Zoom out").clicked() {
                *zoom = (*zoom / 1.25).max(*ZOOM.start());
            }
        });
    });
}

fn canvas(app: &mut FaderApp, ui: &mut egui::Ui, track_height: f32) {
    let zoom = app.playlist.zoom;
    let bars = (app.project.song_ticks() / TICKS_PER_BAR + SPARE_BARS).max(MIN_BARS);
    let size = vec2(
        LABEL_WIDTH + bars as f32 * BAR_WIDTH * zoom,
        RULER_HEIGHT + PLAYLIST_TRACKS as f32 * track_height,
    );
    let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let grid = Grid {
        origin: pos2(rect.left() + LABEL_WIDTH, rect.top() + RULER_HEIGHT),
        bar_width: BAR_WIDTH * zoom,
        track_height,
    };
    if response.hovered() {
        let pinch = ui.input(|i| i.zoom_delta());
        app.playlist.zoom = (zoom * pinch).clamp(*ZOOM.start(), *ZOOM.end());
    }
    interact(app, ui, &response, grid);
    response.context_menu(|ui| context_menu(app, ui));

    let painter = ui.painter_at(rect);
    for track in 0..PLAYLIST_TRACKS {
        let top = grid.origin.y + track as f32 * grid.track_height;
        let row = Rect::from_min_max(
            pos2(rect.left(), top),
            pos2(rect.right(), top + grid.track_height),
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
        let label = app.project.track_name(track);
        let label_area = Rect::from_min_max(row.min, pos2(grid.origin.x - 2.0, row.bottom()));
        painter.with_clip_rect(label_area).text(
            row.left_center() + vec2(6.0, 0.0),
            Align2::LEFT_CENTER,
            label,
            crate::theme::font(crate::theme::SMALL),
            theme::TEXT_DIM,
        );
    }
    for bar in 0..=bars {
        let x = grid.origin.x + bar as f32 * grid.bar_width;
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
                crate::theme::font(crate::theme::SMALL),
                theme::TEXT_DIM,
            );
        }
    }
    for clip in &app.project.clips {
        let clip_rect = grid.clip_rect(&app.project, clip);
        if !ui.is_rect_visible(clip_rect) {
            continue;
        }
        let colour = app
            .project
            .pattern_channel(clip.pattern)
            .map_or(theme::TEXT_DIM, |c| {
                widgets::channel_colour(&app.project, c)
            });
        painter.rect_filled(clip_rect, CLIP_ROUNDING, colour);
        let name = app
            .project
            .patterns
            .get(clip.pattern)
            .map_or("", |p| p.name.as_str());
        painter.with_clip_rect(clip_rect).text(
            clip_rect.left_top() + vec2(4.0, 3.0),
            Align2::LEFT_TOP,
            name,
            crate::theme::font(crate::theme::SMALL),
            CLIP_TEXT,
        );
    }
    audio_clips::draw(app, ui, &painter, grid);
    automation_clips::draw(ui, &painter, &app.project, grid);
    audio_clips::accept_drop(app, ui, grid);
    if app.is_playing() && app.view.song_mode && !app.view.live {
        let tick = app.shared.tick.load(Ordering::Relaxed);
        let x = grid.origin.x + tick as f32 / TICKS_PER_BAR as f32 * grid.bar_width;
        painter.vline(x, rect.y_range(), theme::stroke(1.5, theme::PLAYHEAD));
    }
}

/// Whether a clip of `pattern` fits at `bar` on `track` without running
/// into another clip there.
fn clip_fits(project: &Project, pattern: usize, track: usize, bar: u32) -> bool {
    let bars = |p: usize| project.patterns.get(p).map_or(1, |p| p.bars.max(1));
    let (start, end) = (bar, bar + bars(pattern));
    let clear = |c: &fader_core::AudioClip| {
        c.end() <= start * TICKS_PER_BAR || c.start >= end * TICKS_PER_BAR
    };
    if !project.audio.iter().filter(|c| c.track == track).all(clear) {
        return false;
    }
    project
        .clips
        .iter()
        .filter(|c| c.track == track)
        .all(|c| c.bar + bars(c.pattern) <= start || c.bar >= end)
}

/// Painting: puts the current pattern at a point of the grid if it fits.
fn paint_clip(app: &mut FaderApp, grid: Grid, point: Pos2) {
    let (pattern, track) = (app.view.pattern, grid.track(point.y));
    let bar = grid.bar(point.x).max(0) as u32;
    if clip_fits(&app.project, pattern, track, bar) {
        app.project.clips.push(Clip {
            pattern,
            track,
            bar,
        });
    }
}

/// Deletes every clip a line crosses: patterns, recordings and automation.
fn erase(project: &mut Project, grid: Grid, line: &Line) {
    let mut clips = std::mem::take(&mut project.clips);
    clips.retain(|c| !line.crosses(grid.clip_rect(project, c)));
    project.clips = clips;
    project
        .audio
        .retain(|c| !line.crosses(audio_clips::clip_rect(grid, c)));
    project
        .automation
        .retain(|c| !line.crosses(automation_clips::clip_rect(grid, c)));
}

fn interact(app: &mut FaderApp, ui: &egui::Ui, response: &egui::Response, grid: Grid) {
    let pointer = ui.input(|i| i.pointer.interact_pos());
    let press = ui.input(|i| i.pointer.press_origin());
    let in_grid = |point: &Pos2| point.x >= grid.origin.x;
    let mut area = ui.clip_rect();
    area.min = area.min.max(grid.origin);
    if let Some(line) = app.playlist.eraser.follow(ui, response, area, (0, 0)) {
        erase(&mut app.project, grid, &line);
        return;
    }
    if automation_clips::interact(app, ui, response, grid) {
        if response.secondary_clicked() {
            app.playlist.menu = None;
        }
        return;
    }
    if audio_clips::interact(app, ui, response, grid) {
        return;
    }
    if response.clicked() {
        if let Some(point) = pointer.filter(in_grid) {
            let bar = grid.bar(point.x).max(0) as u32;
            if point.y < grid.origin.y {
                app.send(Command::Seek(bar * TICKS_PER_BAR));
            } else if let Some(index) = grid.hit(&app.project, point) {
                app.view.pattern = app.project.clips[index].pattern;
            } else {
                paint_clip(app, grid, point);
            }
        }
    }
    if response.secondary_clicked() {
        app.playlist.menu = pointer.filter(|p| p.y >= grid.origin.y).map(|point| {
            if let Some(index) = automation_clips::clip_at(&app.project, grid, point) {
                Menu::Automation(index)
            } else if let Some(index) = audio_clips::clip_at(&app.project, grid, point) {
                let along = (point.x - grid.origin.x) / grid.bar_width * TICKS_PER_BAR as f32;
                Menu::Audio(index, along.max(0.0) as u32)
            } else if let Some(index) = grid.hit(&app.project, point) {
                Menu::Clip(index)
            } else {
                Menu::Track(grid.track(point.y))
            }
        });
    }
    let in_tracks = |point: &Pos2| in_grid(point) && point.y >= grid.origin.y;
    if response.drag_started_by(PointerButton::Primary) {
        app.playlist.drag = press.filter(in_grid).and_then(|point| {
            let index = grid.hit(&app.project, point)?;
            Some((
                index,
                grid.bar(point.x) - app.project.clips[index].bar as i64,
            ))
        });
        // A drag from an empty spot paints the current pattern.
        app.playlist.painting = app.playlist.drag.is_none() && press.is_some_and(|p| in_tracks(&p));
        if let Some(point) = press.filter(|_| app.playlist.painting) {
            paint_clip(app, grid, point);
        }
    }
    if response.dragged_by(PointerButton::Primary) {
        if let (Some((index, grab)), Some(point)) = (app.playlist.drag, pointer) {
            if let Some(clip) = app.project.clips.get_mut(index) {
                clip.bar = (grid.bar(point.x) - grab).max(0) as u32;
                clip.track = grid.track(point.y);
            }
        } else if let Some(point) = pointer.filter(|p| app.playlist.painting && in_tracks(p)) {
            paint_clip(app, grid, point);
        }
    }
    if response.drag_stopped() {
        app.playlist.drag = None;
        app.playlist.painting = false;
    }
}

/// The right-click menu: for a clip, its pattern's name, editing its
/// recording, splitting and deleting; for an empty spot, the track's name.
fn context_menu(app: &mut FaderApp, ui: &mut egui::Ui) {
    match app.playlist.menu {
        Some(Menu::Clip(index)) if index < app.project.clips.len() => {
            let pattern = app.project.clips[index].pattern;
            if let Some(pattern) = app.project.patterns.get_mut(pattern) {
                ui.label("Pattern name");
                ui.text_edit_singleline(&mut pattern.name);
            }
            if let Some(channel) = edit_audio_menu(&app.project, ui, pattern) {
                app.edit_pattern_audio(pattern, channel);
                app.playlist.menu = None;
            }
            let split = ui
                .button("Split into tracks")
                .on_hover_text("Give each channel in this pattern its own clip on its own track");
            if split.clicked() {
                app.view.status = match app.project.split_clip(index) {
                    0 => "Nothing to split: the pattern plays fewer than two channels.".to_string(),
                    count => format!("Split into {count} clips, one per channel."),
                };
                app.playlist.menu = None;
                ui.close_menu();
            }
            if ui.button("Delete").clicked() {
                app.project.clips.remove(index);
                app.playlist.menu = None;
                ui.close_menu();
            }
        }
        Some(Menu::Automation(index)) if index < app.project.automation.len() => {
            ui.label(app.project.auto_label(app.project.automation[index].target));
            if ui.button("Delete automation").clicked() {
                app.project.automation.remove(index);
                app.playlist.menu = None;
                ui.close_menu();
            }
        }
        Some(Menu::Audio(index, tick)) if index < app.project.audio.len() => {
            if audio_clips::menu(app, ui, index, tick) {
                app.playlist.menu = None;
                ui.close_menu();
            }
        }
        Some(Menu::Track(track)) => {
            ui.label("Track name");
            let mut name = app
                .project
                .track_names
                .get(track)
                .cloned()
                .unwrap_or_default();
            let edit =
                egui::TextEdit::singleline(&mut name).hint_text(format!("Track {}", track + 1));
            if ui.add(edit).changed() {
                app.project.set_track_name(track, &name);
            }
        }
        _ => ui.close_menu(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clip_fits_where_nothing_on_its_track_overlaps_it() {
        let mut p = Project::new();
        p.clips.push(Clip {
            pattern: 0,
            track: 0,
            bar: 4,
        });
        // Pattern 0 is one bar long.
        assert!(clip_fits(&p, 0, 0, 3));
        assert!(!clip_fits(&p, 0, 0, 4), "taken");
        assert!(clip_fits(&p, 0, 0, 5));
        assert!(clip_fits(&p, 0, 1, 4), "another track is free");
        p.patterns[0].bars = 2;
        assert!(!clip_fits(&p, 0, 0, 3), "a two-bar clip would run into it");
    }

    const GRID: Grid = Grid {
        origin: pos2(70.0, 20.0),
        bar_width: BAR_WIDTH,
        track_height: TRACK_HEIGHT,
    };

    #[test]
    fn grid_maps_points_to_bars_and_tracks() {
        assert_eq!(GRID.bar(70.0 + BAR_WIDTH * 2.5), 2);
        assert_eq!(GRID.track(20.0 + TRACK_HEIGHT * 1.5), 1);
        assert_eq!(GRID.track(-500.0), 0);
        assert_eq!(GRID.track(50_000.0), PLAYLIST_TRACKS - 1);
    }

    #[test]
    fn erasing_deletes_the_clips_crossed_on_that_track_only() {
        let mut project = Project::new();
        for (track, bar) in [(0, 0), (0, 1), (0, 2), (0, 3), (1, 1)] {
            project.clips.push(Clip {
                pattern: 0,
                track,
                bar,
            });
        }
        let at = |bar: f32| pos2(70.0 + BAR_WIDTH * bar, 20.0 + TRACK_HEIGHT * 0.5);
        erase(&mut project, GRID, &Line::new(at(1.5), at(2.5)));
        let left: Vec<_> = project.clips.iter().map(|c| (c.track, c.bar)).collect();
        assert_eq!(left, [(0, 0), (0, 3), (1, 1)]);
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
