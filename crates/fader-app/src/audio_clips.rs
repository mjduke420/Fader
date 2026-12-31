//! Recordings on the playlist. Drag a sample from the browser onto a track to
//! place one, drag it to move it, drag either end to trim it, and right-click
//! it for the rest. They sit on beats; hold Alt to place them freely.

use crate::app::FaderApp;
use crate::playlist::Grid;
use crate::{theme, widgets};
use eframe::egui::{self, pos2, vec2, Align2, Color32, PointerButton, Pos2, Rect};
use fader_core::audio_clip::FOLLOW_BPM_RANGE;
use fader_core::{AudioClip, Project, PPQ, SAMPLER_MAX_TUNE, TICKS_PER_BAR};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Width of the trim handle at each end.
const EDGE: f32 = 6.0;
const HEADER: f32 = 11.0;
/// Peaks kept for each second of a recording, to draw it.
const PEAKS_PER_SECOND: usize = 200;
const COLOUR: Color32 = Color32::from_rgb(0x4f, 0xc3, 0xc9);
const TITLE_TEXT: Color32 = Color32::from_gray(20);
/// Lengths offered to fit a loop to, in bars.
const FIT_BARS: [u32; 5] = [1, 2, 4, 8, 16];

/// What the pointer is dragging.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drag {
    /// A whole clip, grabbed this many ticks from its start.
    Move {
        clip: usize,
        grab: i64,
    },
    Start(usize),
    End(usize),
}

/// Outlines of recordings, worked out once each.
#[derive(Default)]
pub struct Outlines(HashMap<PathBuf, Arc<Vec<f32>>>);

impl Outlines {
    fn get(&mut self, path: &Path, sample: &fader_engine::Sample) -> Arc<Vec<f32>> {
        if let Some(found) = self.0.get(path) {
            return found.clone();
        }
        let columns = sample.frames() * PEAKS_PER_SECOND / sample.rate.max(1) as usize;
        let peaks = Arc::new(crate::waveform::peaks(&sample.data, columns.max(1)));
        self.0.insert(path.to_path_buf(), peaks.clone());
        peaks
    }
}

fn x_of(grid: Grid, tick: u32) -> f32 {
    grid.origin.x + tick as f32 / TICKS_PER_BAR as f32 * grid.bar_width
}

/// The tick under a place on the screen: on a beat unless `free`.
fn tick_at(grid: Grid, x: f32, free: bool) -> i64 {
    let tick = f64::from((x - grid.origin.x) / grid.bar_width) * f64::from(TICKS_PER_BAR);
    let snap = if free { 1.0 } else { f64::from(PPQ) };
    ((tick / snap).round() * snap) as i64
}

pub fn clip_rect(grid: Grid, clip: &AudioClip) -> Rect {
    let top = grid.origin.y + clip.track as f32 * grid.track_height;
    Rect::from_min_max(
        pos2(x_of(grid, clip.start), top),
        pos2(x_of(grid, clip.end()), top + grid.track_height),
    )
    .shrink(1.0)
}

/// The recording under a place on the screen.
pub fn clip_at(project: &Project, grid: Grid, at: Pos2) -> Option<usize> {
    project
        .audio
        .iter()
        .rposition(|clip| clip_rect(grid, clip).contains(at))
}

fn start_drag(project: &Project, grid: Grid, at: Pos2) -> Option<Drag> {
    let clip = clip_at(project, grid, at)?;
    let rect = clip_rect(grid, &project.audio[clip]);
    // On a short clip the middle still moves it.
    let edge = EDGE.min(rect.width() / 4.0);
    Some(if at.x <= rect.left() + edge {
        Drag::Start(clip)
    } else if at.x >= rect.right() - edge {
        Drag::End(clip)
    } else {
        let grab = tick_at(grid, at.x, true) - i64::from(project.audio[clip].start);
        Drag::Move { clip, grab }
    })
}

/// Handles the pointer for recordings. Returns true when it was used here,
/// so the playlist leaves it alone.
pub fn interact(app: &mut FaderApp, ui: &egui::Ui, response: &egui::Response, grid: Grid) -> bool {
    let (pointer, press, free) = ui.input(|i| {
        let pointer = &i.pointer;
        (
            pointer.interact_pos(),
            pointer.press_origin(),
            i.modifiers.alt,
        )
    });
    if response.drag_started_by(PointerButton::Primary) {
        app.playlist.audio_drag = press.and_then(|at| start_drag(&app.project, grid, at));
    }
    if let (Some(drag), Some(at)) = (app.playlist.audio_drag, pointer) {
        apply_drag(app, grid, drag, at, free);
    }
    if response.drag_stopped() {
        return app.playlist.audio_drag.take().is_some();
    }
    if app.playlist.audio_drag.is_some() {
        return true;
    }
    if let Some(at) = response.hover_pos() {
        if let Some(Drag::Start(_) | Drag::End(_)) = start_drag(&app.project, grid, at) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
    }
    response.clicked() && pointer.is_some_and(|at| clip_at(&app.project, grid, at).is_some())
}

fn apply_drag(app: &mut FaderApp, grid: Grid, drag: Drag, at: Pos2, free: bool) {
    let (Drag::Move { clip: index, .. } | Drag::Start(index) | Drag::End(index)) = drag;
    let bpm = app.project.bpm;
    let total = match (drag, app.project.audio.get(index)) {
        (Drag::End(_), Some(clip)) => {
            let path = clip.path.clone();
            match app.sample(&path) {
                Some(sample) => sample.seconds(),
                None => return,
            }
        }
        _ => 0.0,
    };
    let Some(clip) = app.project.audio.get_mut(index) else {
        return;
    };
    let tick = |x: f32| tick_at(grid, x, free).max(0) as u32;
    match drag {
        Drag::Move { grab, .. } => {
            let offset = grab as f32 / TICKS_PER_BAR as f32 * grid.bar_width;
            clip.start = tick(at.x - offset);
            clip.track = grid.track(at.y);
        }
        Drag::Start(_) => clip.trim_start(tick(at.x), bpm),
        Drag::End(_) => clip.trim_end(tick(at.x), bpm, total),
    }
}

/// Takes a sample dragged from the browser and let go over the tracks,
/// showing where it will land meanwhile.
pub fn accept_drop(app: &mut FaderApp, ui: &egui::Ui, grid: Grid) {
    if !egui::DragAndDrop::has_payload_of_type::<PathBuf>(ui.ctx()) {
        return;
    }
    let (pointer, released, free) = ui.input(|i| {
        let pointer = &i.pointer;
        (
            pointer.interact_pos(),
            pointer.any_released(),
            i.modifiers.alt,
        )
    });
    let Some(at) = pointer.filter(|at| {
        ui.clip_rect().contains(*at) && at.x >= grid.origin.x && at.y >= grid.origin.y
    }) else {
        return;
    };
    let (track, tick) = (grid.track(at.y), tick_at(grid, at.x, free).max(0) as u32);
    let corner = pos2(
        x_of(grid, tick),
        grid.origin.y + track as f32 * grid.track_height,
    );
    let ghost = Rect::from_min_size(corner, vec2(grid.bar_width, grid.track_height));
    ui.painter().rect_stroke(
        ghost,
        crate::theme::ROUNDING,
        theme::stroke(2.0, theme::ACCENT),
    );
    if released {
        if let Some(path) = egui::DragAndDrop::take_payload::<PathBuf>(ui.ctx()) {
            app.place_audio_clip(&path, Some((track, tick)));
        }
    }
}

pub fn draw(app: &mut FaderApp, ui: &egui::Ui, painter: &egui::Painter, grid: Grid) {
    for index in 0..app.project.audio.len() {
        let clip = app.project.audio[index].clone();
        let rect = clip_rect(grid, &clip);
        if !ui.is_rect_visible(rect) {
            continue;
        }
        let colour = if clip.mute { theme::TEXT_DIM } else { COLOUR };
        painter.rect_filled(rect, crate::theme::ROUNDING, colour.gamma_multiply(0.25));
        let header = Rect::from_min_max(rect.min, pos2(rect.right(), rect.top() + HEADER));
        painter.rect_filled(header, crate::theme::ROUNDING, colour);
        let sample = app.sample(&clip.path);
        let title = match (&sample, clip.follow_bpm > 0.0) {
            (None, _) => format!("{} (file missing)", clip.name),
            (_, true) => format!("{} · in tempo", clip.name),
            (_, false) => clip.name.clone(),
        };
        painter
            .with_clip_rect(header.intersect(painter.clip_rect()))
            .text(
                header.left_center() + vec2(4.0, 0.0),
                Align2::LEFT_CENTER,
                title,
                crate::theme::font(crate::theme::SMALL),
                TITLE_TEXT,
            );
        if let Some(sample) = sample {
            let peaks = app.outlines.get(&clip.path, &sample);
            outline(painter, rect, &clip, app.project.bpm, &peaks, colour);
        }
        painter.rect_stroke(rect, crate::theme::ROUNDING, theme::stroke(1.0, colour));
    }
}

fn outline(
    painter: &egui::Painter,
    rect: Rect,
    clip: &AudioClip,
    bpm: f32,
    peaks: &[f32],
    colour: Color32,
) {
    let area = Rect::from_min_max(pos2(rect.left(), rect.top() + HEADER), rect.max);
    let seen = area.intersect(painter.clip_rect());
    let seconds = clip.seconds_per_tick(bpm) * f64::from(clip.len);
    let at = |x: f32| {
        let along = f64::from((x - area.left()) / area.width());
        ((f64::from(clip.offset) + along * seconds) * PEAKS_PER_SECOND as f64) as usize
    };
    let mut x = seen.left();
    while x < seen.right() {
        let (from, to) = (at(x), at(x + 1.0).max(at(x) + 1));
        let Some(column) = peaks.get(from..to.min(peaks.len())) else {
            break;
        };
        let peak = column.iter().fold(0.0f32, |m, p| m.max(*p)).min(1.0);
        let half = (peak * area.height() / 2.0 - 1.0).max(0.5);
        let line = area.center().y - half..=area.center().y + half;
        painter.vline(x, line, theme::stroke(1.0, colour));
        x += 1.0;
    }
}

/// The right-click menu of a recording, opened over `tick`. Returns true
/// when it is done with.
pub fn menu(app: &mut FaderApp, ui: &mut egui::Ui, index: usize, tick: u32) -> bool {
    let bpm = app.project.bpm;
    let tracks: Vec<String> = app.project.mixer.iter().map(|t| t.name.clone()).collect();
    let Some(clip) = app.project.audio.get_mut(index) else {
        return true;
    };
    ui.label("Recording");
    ui.text_edit_singleline(&mut clip.name);
    ui.separator();
    let mut follows = clip.follow_bpm > 0.0;
    ui.horizontal(|ui| {
        let tip = "Stretches it to the song's tempo without changing its pitch";
        if ui
            .checkbox(&mut follows, "Follow tempo")
            .on_hover_text(tip)
            .changed()
        {
            clip.follow_bpm = if follows { bpm } else { 0.0 };
        }
        if follows {
            let range = FOLLOW_BPM_RANGE.0..=FOLLOW_BPM_RANGE.1;
            let value = egui::DragValue::new(&mut clip.follow_bpm)
                .range(range)
                .speed(0.1)
                .max_decimals(2)
                .prefix("made at ")
                .suffix(" bpm");
            ui.add(value);
        }
    });
    ui.horizontal(|ui| {
        ui.label("Fit to");
        for bars in FIT_BARS {
            if ui
                .small_button(bars.to_string())
                .on_hover_text("Makes this last so many bars, and follow the tempo")
                .clicked()
            {
                clip.fit_bars(bars, bpm);
            }
        }
        ui.label("bars");
    });
    let tune = widgets::slider(ui, &mut clip.tune, -SAMPLER_MAX_TUNE..=SAMPLER_MAX_TUNE);
    ui.add(tune.step_by(0.1).suffix(" st").text("Tune"));
    let volume = widgets::slider(ui, &mut clip.volume, 0.0..=1.25);
    ui.add(volume.text("Volume"));
    ui.checkbox(&mut clip.mute, "Mute");
    let into = tracks
        .get(clip.mixer_track)
        .map_or("Master", String::as_str);
    ui.menu_button(format!("Mixer track: {into}"), |ui| {
        egui::ScrollArea::vertical()
            .max_height(260.0)
            .show(ui, |ui| {
                for (track, name) in tracks.iter().enumerate() {
                    crate::widgets::pick_value(ui, &mut clip.mixer_track, track, name);
                }
            });
    });
    ui.separator();
    let path = clip.path.clone();
    let mut done = false;
    if ui.button("Split here").clicked() {
        if !app.project.split_audio_clip(index, tick) {
            app.view.status = "Too near its end to split.".into();
        }
        done = true;
    }
    if ui
        .button("Slice to a pattern")
        .on_hover_text("For a drum break: a slice on each key, and a pattern that plays them")
        .clicked()
    {
        app.slice_break(&path);
        done = true;
    }
    if ui.button("Duplicate").clicked() {
        let mut copy = app.project.audio[index].clone();
        copy.start = copy.end();
        app.project.audio.push(copy);
        done = true;
    }
    if ui.button("Delete").clicked() {
        app.project.audio.remove(index);
        done = true;
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::playlist::{BAR_WIDTH, TRACK_HEIGHT};

    const GRID: Grid = Grid {
        origin: pos2(70.0, 20.0),
        bar_width: BAR_WIDTH,
        track_height: TRACK_HEIGHT,
    };

    #[test]
    fn places_snap_to_beats_unless_free() {
        let x = 70.0 + BAR_WIDTH * 1.3;
        assert_eq!(tick_at(GRID, x, false), i64::from(TICKS_PER_BAR + PPQ));
        assert_eq!(tick_at(GRID, x, true), 499);
    }

    #[test]
    fn ends_trim_and_the_middle_moves() {
        let mut p = Project::new();
        p.bpm = 120.0;
        p.add_audio_clip("A", "/a.wav".into(), 4.0, 1, TICKS_PER_BAR);
        let y = 20.0 + TRACK_HEIGHT * 1.5;
        let at = |bars: f32, nudge: f32| pos2(70.0 + BAR_WIDTH * bars + nudge, y);
        assert_eq!(start_drag(&p, GRID, at(1.0, 3.0)), Some(Drag::Start(0)));
        assert_eq!(start_drag(&p, GRID, at(3.0, -3.0)), Some(Drag::End(0)));
        let middle = start_drag(&p, GRID, at(2.0, 0.0));
        let grab = i64::from(TICKS_PER_BAR);
        assert_eq!(middle, Some(Drag::Move { clip: 0, grab }));
        assert_eq!(start_drag(&p, GRID, at(3.5, 0.0)), None);
    }
}
