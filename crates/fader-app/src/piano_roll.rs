//! The piano roll: notes of the selected channel in the current pattern.
//! Click to add a note, drag to move it, drag its right edge to make it
//! longer or shorter, right-click to delete, Shift-click to make it a slide
//! note. The bar along the top zooms, sets how finely notes snap, and picks
//! what the lane underneath edits (each note's volume or pan). The row under
//! it sets the song's key, which new notes keep to, and paints whole chords.

use crate::app::FaderApp;
use crate::note_lane::{self, Lane};
use crate::{theme, widgets};
use eframe::egui::{
    self, pos2, vec2, Align, Align2, FontId, Layout, PointerButton, Pos2, Rect, Sense,
};
use fader_core::singing::{Scale, KEY_NAMES};
use fader_core::{ChordKind, Note, SongKey, ROOT_NOTE, STEPS_PER_BAR, TICKS_PER_STEP};
use std::sync::atomic::Ordering;

mod select;

pub use select::{chop, copy, cut, delete, paste, select_all};

/// What a click and drag on the notes does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    /// Add, move, resize and (right-click) delete single notes.
    #[default]
    Paint,
    /// Pick notes with a box or clicks, move them as a group, copy and paste.
    Select,
}

const KEY_HEIGHT: f32 = 14.0;
const STEP_WIDTH: f32 = 22.0;
pub const KEYS_WIDTH: f32 = 52.0;
const LOWEST: u8 = 24;
const HIGHEST: u8 = 107;
/// Pixels from a note's right edge that grab it for resizing.
const RESIZE_GRIP: f32 = 6.0;
const MIN_ZOOM: f32 = 0.5;
const MAX_ZOOM: f32 = 6.0;
const ZOOM_STEP: f32 = 1.25;
/// How finely notes snap, in ticks, and the note length that makes. The
/// "T" sizes are triplets: three in the time of two, for trap hat rolls.
const SNAPS: [(u32, &str); 6] = [
    (TICKS_PER_STEP, "1/16"),
    (TICKS_PER_STEP / 2, "1/32"),
    (TICKS_PER_STEP / 4, "1/64"),
    (TICKS_PER_STEP * 4 / 3, "1/8T"),
    (TICKS_PER_STEP * 2 / 3, "1/16T"),
    (TICKS_PER_STEP / 3, "1/32T"),
];
/// Grid lines closer together than this are left out.
const MIN_LINE_GAP: f32 = 6.0;
const LANE_GAP: f32 = 6.0;

pub struct PianoState {
    pub tool: Tool,
    drag: Option<Drag>,
    /// Selected notes (by value) and the (pattern, channel) they are in.
    selected: Vec<Note>,
    select_view: (usize, usize),
    select_drag: Option<select::SelectDrag>,
    /// Copied notes, the first starting at 0.
    clipboard: Vec<Note>,
    /// Where the next paste goes, in ticks.
    paste_at: Option<u32>,
    /// Length given to new notes: that of the last note edited.
    last_len: u32,
    scrolled_to_root: bool,
    /// How far the time axis is stretched; 1 is the usual size.
    zoom: f32,
    /// The snap size in ticks.
    snap: u32,
    /// New notes are slide notes.
    slide: bool,
    /// Notes painted or moved keep to the song's key.
    lock: bool,
    /// What each click paints, when it is more than one note.
    chord: Option<ChordKind>,
    /// What the lane under the notes edits.
    pub lane: Lane,
    /// How far the notes are scrolled sideways, for the lane to follow.
    scroll_x: f32,
}

impl Default for PianoState {
    fn default() -> Self {
        Self {
            tool: Tool::Paint,
            drag: None,
            selected: Vec::new(),
            select_view: (0, 0),
            select_drag: None,
            clipboard: Vec::new(),
            paste_at: None,
            last_len: 0,
            scrolled_to_root: false,
            zoom: 1.0,
            snap: TICKS_PER_STEP,
            slide: false,
            lock: true,
            chord: None,
            lane: Lane::default(),
            scroll_x: 0.0,
        }
    }
}

impl PianoState {
    /// The snap size in ticks: the smallest move and the shortest note.
    fn unit(&self) -> u32 {
        self.snap.clamp(1, TICKS_PER_STEP * 4)
    }

    /// The key notes are kept to: none while the lock is off.
    fn locked_key(&self, key: SongKey) -> SongKey {
        if self.lock {
            key
        } else {
            SongKey::default()
        }
    }

    /// The notes a click on a pitch paints.
    fn painted(&self, pitch: u8, key: SongKey) -> Vec<u8> {
        let root = self.locked_key(key).nearest(pitch);
        self.chord
            .map_or_else(|| vec![root], |kind| kind.pitches(root, key))
    }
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
    /// Width of one step on screen, which zooming changes.
    step_width: f32,
}

impl Grid {
    fn x(self, tick: u32) -> f32 {
        self.origin.x + tick as f32 / TICKS_PER_STEP as f32 * self.step_width
    }

    fn y(self, pitch: u8) -> f32 {
        self.origin.y + (HIGHEST - pitch.clamp(LOWEST, HIGHEST)) as f32 * KEY_HEIGHT
    }

    fn tick(self, x: f32) -> i64 {
        ((x - self.origin.x) / self.step_width * TICKS_PER_STEP as f32) as i64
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
            ((LOWEST..=HIGHEST).contains(&note.pitch) && rect.contains(point)).then(|| {
                // Leave most of a tiny note for moving it.
                let grip = RESIZE_GRIP.min(rect.width() * 0.4);
                (index, point.x > rect.right() - grip)
            })
        })
    }
}

/// Floors a position to the snap size.
fn snap(tick: i64, unit: u32) -> u32 {
    let unit = unit.max(1) as i64;
    (tick.max(0) / unit * unit) as u32
}

/// The piano roll as a docked panel, for the selected channel.
pub fn panel(app: &mut FaderApp, ui: &mut egui::Ui) {
    if app.project.channels.is_empty() {
        ui.label("Add a channel to write notes for it.");
        return;
    }
    let bars = app
        .project
        .patterns
        .get(app.view.pattern)
        .map_or(1, |p| p.bars);
    controls(app, ui);
    let step_width = STEP_WIDTH * app.piano.zoom;
    let size = vec2(
        KEYS_WIDTH + (bars * STEPS_PER_BAR) as f32 * step_width,
        (HIGHEST - LOWEST + 1) as f32 * KEY_HEIGHT,
    );
    // The lane sits at the bottom and the notes fill exactly what is left
    // above it, so the window keeps whatever size it is given. The lane
    // follows the notes' sideways scroll from the frame before.
    let scroll_x = app.piano.scroll_x;
    let bottom_up = Layout::bottom_up(Align::Min);
    let roll = ui.with_layout(bottom_up, |ui| {
        note_lane::show(app, ui, step_width, scroll_x);
        ui.add_space(LANE_GAP);
        ui.with_layout(Layout::top_down(Align::Min), |ui| {
            notes_area(app, ui, size, bars)
        })
        .inner
    });
    app.piano.scroll_x = roll.inner;
}

/// The keys, grid and notes, in a scrolling area; returns its sideways scroll.
fn notes_area(app: &mut FaderApp, ui: &mut egui::Ui, size: egui::Vec2, bars: u32) -> f32 {
    let (pattern, channel) = (app.view.pattern, app.view.selected);
    let step_width = STEP_WIDTH * app.piano.zoom;
    let snap_unit = app.piano.unit();
    let total_ticks = bars * STEPS_PER_BAR * TICKS_PER_STEP;
    let roll = egui::ScrollArea::both()
        .id_salt("piano_notes")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
            let grid = Grid {
                origin: pos2(rect.left() + KEYS_WIDTH, rect.top()),
                step_width,
            };
            if response.hovered() {
                // Ctrl and the mouse wheel (or a pinch) zooms too.
                let pinch = ui.input(|i| i.zoom_delta());
                app.piano.zoom = (app.piano.zoom * pinch).clamp(MIN_ZOOM, MAX_ZOOM);
            }
            if !app.piano.scrolled_to_root {
                let root_row = Rect::from_min_size(
                    pos2(rect.left(), grid.y(ROOT_NOTE)),
                    vec2(1.0, KEY_HEIGHT),
                );
                ui.scroll_to_rect(root_row, Some(egui::Align::Center));
                app.piano.scrolled_to_root = true;
            }
            let keys_left = ui.clip_rect().left().max(rect.left());
            match app.piano.tool {
                Tool::Paint => interact(app, ui, &response, grid, keys_left, total_ticks),
                Tool::Select => select::interact(app, ui, &response, grid, keys_left),
            }

            let painter = ui.painter_at(rect);
            let key = app.project.key;
            paint_grid(&painter, ui.clip_rect(), rect, grid, bars, snap_unit, key);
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
                // Louder notes are brighter; slide notes are orange with a ramp.
                let colour = if note.slide {
                    theme::ACCENT
                } else {
                    theme::NOTE
                };
                let loudness = 0.45 + 0.55 * note.vel as f32 / 127.0;
                painter.rect_filled(note_rect, 2.0, colour.gamma_multiply(loudness));
                let outline = if app.piano.is_selected(note) {
                    theme::stroke(2.0, theme::TEXT)
                } else {
                    theme::stroke(1.0, theme::GRID_STRONG)
                };
                painter.rect_stroke(note_rect, 2.0, outline);
                if note.slide {
                    painter.line_segment(
                        [note_rect.left_bottom(), note_rect.right_top()],
                        theme::stroke(1.0, theme::GRID_STRONG),
                    );
                }
            }
            if app.piano.tool == Tool::Select {
                select::paint(&painter, &app.piano, grid, rect);
            }
            if app.is_playing() && app.view.pattern_mode() {
                let x = grid.x(app.shared.tick.load(Ordering::Relaxed));
                painter.vline(x, rect.y_range(), theme::stroke(1.5, theme::PLAYHEAD));
            }
            paint_keys(&painter, ui.clip_rect(), keys_left, grid);
        });
    roll.state.offset.x
}

/// A button in the select tools, greyed out when it can do nothing.
fn tool_button(ui: &mut egui::Ui, enabled: bool, label: &str, keys: &str) -> bool {
    ui.add_enabled(enabled, egui::Button::new(label).small())
        .on_hover_text(keys)
        .clicked()
}

/// The Paint / Select toggle and, for Select, the editing buttons.
fn tools(app: &mut FaderApp, ui: &mut egui::Ui) {
    let state = &mut app.piano;
    ui.selectable_value(&mut state.tool, Tool::Paint, "Paint")
        .on_hover_text("Click to add notes, drag to move or lengthen one, right-click to delete");
    ui.selectable_value(&mut state.tool, Tool::Select, "Select")
        .on_hover_text("Drag a box or click notes (Shift adds), drag to move them together");
    if state.tool != Tool::Select {
        return;
    }
    let (some, pasteable) = (state.has_selection(), state.can_paste());
    let ctx = ui.ctx().clone();
    ui.add_space(4.0);
    if tool_button(ui, some, "Copy", "Ctrl+C") {
        copy(app, &ctx);
    }
    if tool_button(ui, some, "Cut", "Ctrl+X") {
        cut(app, &ctx);
    }
    if tool_button(
        ui,
        pasteable,
        "Paste",
        "Ctrl+V · at the orange line; click an empty spot to move it",
    ) {
        paste(app);
    }
    if tool_button(ui, some, "Delete", "Delete") {
        delete(app);
    }
    if tool_button(
        ui,
        some,
        "Chop",
        "Cut the selected notes into repeats the snap size long: draw a long hat, pick 1/32T, chop",
    ) {
        chop(app);
    }
    if tool_button(ui, true, "All", "Ctrl+A") {
        select_all(app);
    }
}

/// The bar along the top: tool, zoom, snap, slide notes and the lane's subject.
fn controls(app: &mut FaderApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        tools(app, ui);
        ui.separator();
        let state = &mut app.piano;
        ui.label("Zoom");
        if ui.small_button("-").clicked() {
            state.zoom = (state.zoom / ZOOM_STEP).max(MIN_ZOOM);
        }
        ui.label(format!("{:.0}%", state.zoom * 100.0));
        if ui.small_button("+").clicked() {
            state.zoom = (state.zoom * ZOOM_STEP).min(MAX_ZOOM);
        }
        ui.separator();
        ui.label("Snap");
        for (parts, label) in SNAPS {
            ui.selectable_value(&mut state.snap, parts, label)
                .on_hover_text("The smallest move and the shortest note");
        }
        ui.separator();
        ui.toggle_value(&mut state.slide, "Slide").on_hover_text(
            "New notes are slide notes: they glide the note already playing to their pitch. \
             Shift-click a note to switch it.",
        );
        ui.separator();
        for lane in Lane::ALL {
            ui.selectable_value(&mut state.lane, lane, lane.label())
                .on_hover_text("What the lane under the notes sets for each note");
        }
    });
    harmony_controls(app, ui);
}

/// The song's key, keeping notes to it, and what the paint tool paints.
fn harmony_controls(app: &mut FaderApp, ui: &mut egui::Ui) {
    let mut fit = false;
    ui.horizontal(|ui| {
        let key = &mut app.project.key;
        ui.label("Key");
        egui::ComboBox::from_id_salt("song_key")
            .selected_text(KEY_NAMES[usize::from(key.root % 12)])
            .width(44.0)
            .show_ui(ui, |ui| {
                for (root, name) in (0u8..).zip(KEY_NAMES) {
                    ui.selectable_value(&mut key.root, root, name);
                }
            });
        egui::ComboBox::from_id_salt("song_scale")
            .selected_text(scale_label(key.scale))
            .width(124.0)
            .show_ui(ui, |ui| {
                for scale in Scale::ALL {
                    ui.selectable_value(&mut key.scale, scale, scale_label(scale));
                }
            })
            .response
            .on_hover_text("The song's key. Its notes are the light rows");
        let has_key = key.scale != Scale::Chromatic;
        ui.add_enabled_ui(has_key, |ui| {
            ui.toggle_value(&mut app.piano.lock, "Lock")
                .on_hover_text("Notes you paint or move stay in the key");
            fit = ui
                .button("Fit notes")
                .on_hover_text(
                    "Moves this channel's notes in this pattern to the nearest in the key, \
                     or only the selected ones",
                )
                .clicked();
        });
        ui.separator();
        ui.label("Chord");
        let chord = &mut app.piano.chord;
        egui::ComboBox::from_id_salt("chord")
            .selected_text(chord.map_or("Off", ChordKind::label))
            .width(110.0)
            .show_ui(ui, |ui| {
                ui.selectable_value(chord, None, "Off");
                for kind in ChordKind::ALL {
                    ui.selectable_value(chord, Some(kind), kind.label());
                }
            })
            .response
            .on_hover_text("Paint a whole chord with each click, up from the note clicked");
    });
    if fit {
        select::fit_to_key(app);
    }
}

fn scale_label(scale: Scale) -> &'static str {
    match scale {
        Scale::Chromatic => "No scale",
        other => other.label(),
    }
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
    let key = app.project.key;
    let Some(notes) = app
        .project
        .patterns
        .get_mut(pattern)
        .map(|p| p.notes_mut(channel))
    else {
        return;
    };
    let state = &mut app.piano;
    let unit = state.unit();
    let slide = state.slide;
    let new_len = if state.last_len == 0 {
        TICKS_PER_STEP
    } else {
        state.last_len
    };
    let last_start = total_ticks.saturating_sub(unit);
    let painted = |pitches: &[u8], x: f32| -> Vec<Note> {
        let start = snap(grid.tick(x), unit).min(last_start);
        let note = |&pitch: &u8| Note {
            start,
            len: new_len,
            pitch,
            vel: 100,
            pan: 0.0,
            slide,
        };
        pitches.iter().map(note).collect()
    };
    let mut audition = Vec::new();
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
            audition = vec![grid.pitch(point.y)];
            let shift = ui.input(|i| i.modifiers.shift);
            match grid.hit(notes, point) {
                _ if on_keys(point) => {}
                Some((index, _)) if shift => notes[index].slide = !notes[index].slide,
                Some(_) => {}
                None => {
                    audition = state.painted(grid.pitch(point.y), key);
                    notes.extend(painted(&audition, point.x));
                }
            }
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
            state.drag = match grid.hit(notes, point) {
                Some((index, resize)) => Some(Drag {
                    view: (pattern, channel),
                    index,
                    resize,
                    grab: grid.tick(point.x) - notes[index].start as i64,
                }),
                None => {
                    audition = state.painted(grid.pitch(point.y), key);
                    notes.extend(painted(&audition, point.x));
                    // A chord stays where it was put; one note follows on.
                    (audition.len() == 1).then(|| Drag {
                        view: (pattern, channel),
                        index: notes.len() - 1,
                        resize: false,
                        grab: 0,
                    })
                }
            };
        }
    }
    if response.dragged_by(PointerButton::Primary) {
        if let (Some(drag), Some(point)) = (&state.drag, pointer) {
            if let Some(note) = notes.get_mut(drag.index) {
                if drag.resize {
                    let end = snap(grid.tick(point.x) + unit as i64, unit);
                    note.len = end.saturating_sub(note.start).max(unit);
                } else {
                    note.start = snap(grid.tick(point.x) - drag.grab, unit).min(last_start);
                    let pitch = grid.pitch(point.y);
                    // One outside the key can still be moved in time alone.
                    if pitch != note.pitch {
                        note.pitch = state.locked_key(key).nearest(pitch);
                    }
                }
            }
        }
    }
    if response.drag_stopped() {
        if let Some(note) = state.drag.take().and_then(|d| notes.get(d.index)) {
            state.last_len = note.len;
        }
    }
    for pitch in audition {
        app.tap(channel, pitch);
    }
}

fn paint_grid(
    painter: &egui::Painter,
    clip: Rect,
    rect: Rect,
    grid: Grid,
    bars: u32,
    snap_unit: u32,
    key: SongKey,
) {
    for pitch in LOWEST..=HIGHEST {
        let top = grid.y(pitch);
        if top > clip.bottom() || top + KEY_HEIGHT < clip.top() {
            continue;
        }
        let row = Rect::from_min_max(
            pos2(grid.origin.x, top),
            pos2(rect.right(), top + KEY_HEIGHT),
        );
        let dark = if key.scale == Scale::Chromatic {
            widgets::is_black_key(pitch)
        } else {
            !key.allows(pitch)
        };
        let fill = match (dark, key.scale) {
            (true, Scale::Chromatic) => theme::ROW_DARK,
            (true, _) => theme::WELL,
            (false, _) => theme::ROW_LIGHT,
        };
        painter.rect_filled(row, 0.0, fill);
        if key.scale != Scale::Chromatic && pitch % 12 == key.root {
            painter.rect_filled(row, 0.0, theme::ACCENT.gamma_multiply(0.10));
        }
        if pitch % 12 == 0 {
            painter.hline(
                row.x_range(),
                row.bottom(),
                theme::stroke(1.0, theme::GRID_STRONG),
            );
        }
    }
    // Draw the snap lines too, when zoomed in far enough to tell them apart.
    let unit = snap_unit.max(1);
    let gap = grid.step_width * unit as f32 / TICKS_PER_STEP as f32;
    let visible = |x: f32| x >= clip.left() && x <= clip.right();
    if unit != TICKS_PER_STEP && gap >= MIN_LINE_GAP {
        let ticks = bars * STEPS_PER_BAR * TICKS_PER_STEP;
        for tick in (0..=ticks).step_by(unit as usize) {
            let x = grid.x(tick);
            if tick % TICKS_PER_STEP != 0 && visible(x) {
                painter.vline(x, rect.y_range(), theme::stroke(0.5, theme::GRID));
            }
        }
    }
    for step in 0..=bars * STEPS_PER_BAR {
        let x = grid.x(step * TICKS_PER_STEP);
        if !visible(x) {
            continue;
        }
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
        step_width: STEP_WIDTH,
    };

    #[test]
    fn snap_floors_to_the_step_and_never_goes_negative() {
        assert_eq!(snap(0, TICKS_PER_STEP), 0);
        assert_eq!(
            snap(TICKS_PER_STEP as i64 + 5, TICKS_PER_STEP),
            TICKS_PER_STEP
        );
        assert_eq!(snap(-40, TICKS_PER_STEP), 0);
    }

    #[test]
    fn finer_snaps_allow_shorter_notes() {
        let mut state = PianoState::default();
        assert_eq!(state.unit(), TICKS_PER_STEP);
        state.snap = TICKS_PER_STEP / 4;
        assert_eq!(state.unit(), TICKS_PER_STEP / 4);
        assert_eq!(
            snap(TICKS_PER_STEP as i64 + 7, state.unit()),
            TICKS_PER_STEP + 6
        );
    }

    #[test]
    fn painting_keeps_to_the_key_and_builds_chords() {
        let mut state = PianoState::default();
        let key = SongKey {
            root: 9,
            scale: Scale::Minor,
        };
        assert_eq!(state.painted(61, key), [60]);
        assert_eq!(state.painted(61, SongKey::default()), [61]);
        state.chord = Some(ChordKind::InKey);
        assert_eq!(state.painted(58, key), [57, 60, 64]);
        state.lock = false;
        assert_eq!(state.painted(58, key)[0], 58);
    }

    #[test]
    fn triplet_snaps_fit_three_in_the_time_of_two() {
        let ticks = |label: &str| SNAPS.iter().find(|(_, l)| *l == label).unwrap().0;
        assert_eq!(ticks("1/16T") * 3, ticks("1/16") * 2);
        assert_eq!(ticks("1/32T") * 3, ticks("1/32") * 2);
        assert_eq!(ticks("1/8T") * 3, ticks("1/16") * 4);
        // Every snap divides a bar evenly, so the grid lines land on the bar.
        assert!(SNAPS
            .iter()
            .all(|(t, _)| (TICKS_PER_STEP * STEPS_PER_BAR).is_multiple_of(*t)));
    }

    #[test]
    fn zooming_stretches_the_time_axis_only() {
        let wide = Grid {
            step_width: STEP_WIDTH * 2.0,
            ..GRID
        };
        assert_eq!(wide.x(TICKS_PER_STEP) - wide.origin.x, STEP_WIDTH * 2.0);
        assert_eq!(
            wide.tick(wide.x(5 * TICKS_PER_STEP) + 0.5),
            5 * TICKS_PER_STEP as i64
        );
        assert_eq!(wide.y(60), GRID.y(60));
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
            pan: 0.0,
            slide: false,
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
