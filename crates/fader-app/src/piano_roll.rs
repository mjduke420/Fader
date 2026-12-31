//! The piano roll: notes of the selected channel in the current pattern.
//! Click to add a note, drag to move it, drag its right edge to make it
//! longer or shorter, right-click to delete, Shift-click to make it a slide
//! note. The tools beside the keys zoom, set how finely notes snap and the
//! song's key, which new notes keep to, paint whole chords, and pick what the
//! lane underneath edits (each note's volume or pan). Keys held down on the
//! MIDI or typing keyboard light up, with their rows across the notes.

use crate::app::FaderApp;
use crate::eraser::Eraser;
use crate::keys::Keys;
use crate::note_lane::{self, Lane};
use crate::write::Timeline;
use crate::{gauges, theme, widgets};
use eframe::egui::{
    self, pos2, vec2, Align2, PointerButton, Pos2, Rect, RichText, Sense, UiBuilder,
};
use fader_core::singing::Scale;
use fader_core::{ChordKind, Note, SongKey, ROOT_NOTE, STEPS_PER_BAR, TICKS_PER_STEP};
use std::sync::atomic::Ordering;

mod erase;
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
/// A whole pattern is stretched to the window up to this, until it is
/// zoomed by hand.
const MAX_FIT: f32 = 2.2;
/// How much of the light a held key's row takes.
const ROW_LIGHT: f32 = 0.22;

pub struct PianoState {
    pub tool: Tool,
    drag: Option<Drag>,
    /// Deletes notes while dragging with Ctrl held.
    eraser: Eraser,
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
    /// What each click paints, when it is more than one note.
    chord: Option<ChordKind>,
    /// What the lane under the notes edits.
    pub lane: Lane,
    /// How far the notes are scrolled sideways, for the rack, the ruler and
    /// the lane to follow.
    pub scroll_x: f32,
    /// Where the rack or the ruler asked to scroll to.
    scroll_wanted: Option<f32>,
    /// The pattern is stretched to the window, until zoomed by hand.
    fit: bool,
}

impl Default for PianoState {
    fn default() -> Self {
        Self {
            tool: Tool::Paint,
            drag: None,
            eraser: Eraser::default(),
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
            chord: None,
            lane: Lane::default(),
            scroll_x: 0.0,
            scroll_wanted: None,
            fit: true,
        }
    }
}

impl PianoState {
    /// How wide a step is, for a pattern of `steps` in `room` pixels.
    pub fn step_width(&mut self, steps: u32, room: f32) -> f32 {
        if self.fit {
            let fits = room / steps.max(1) as f32 / STEP_WIDTH;
            self.zoom = fits.clamp(MIN_ZOOM, MAX_FIT);
        }
        STEP_WIDTH * self.zoom
    }

    pub fn scroll_to(&mut self, x: f32) {
        self.scroll_wanted = Some(x);
    }

    fn zoom_by(&mut self, factor: f32) {
        if factor != 1.0 {
            self.fit = false;
            self.zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        }
    }

    /// The snap size in ticks: the smallest move and the shortest note.
    fn unit(&self) -> u32 {
        self.snap.clamp(1, TICKS_PER_STEP * 4)
    }

    /// The notes a click on a pitch paints, kept to the key `locked`.
    fn painted(&self, pitch: u8, locked: SongKey, key: SongKey) -> Vec<u8> {
        let root = locked.nearest(pitch);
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

/// The piano roll of the selected channel, in `area`, with its notes under
/// the steps they line up with.
pub fn panel(app: &mut FaderApp, ui: &mut egui::Ui, area: Rect, time: Timeline) {
    if app.project.channels.is_empty() {
        return;
    }
    let keys = time.left - KEYS_WIDTH;
    let side = area.with_max_x(keys - 10.0);
    ui.allocate_new_ui(UiBuilder::new().max_rect(side), |ui| {
        ui.set_clip_rect(side.expand(2.0));
        egui::ScrollArea::vertical()
            .id_salt("piano_tools")
            .auto_shrink([false, false])
            .show(ui, |ui| controls(app, ui));
    });
    let size = vec2(
        KEYS_WIDTH + time.steps() as f32 * time.step_width,
        (HIGHEST - LOWEST + 1) as f32 * KEY_HEIGHT,
    );
    let right = area.with_min_x(keys);
    let lane = right.with_min_y(right.bottom() - note_lane::HEIGHT);
    let notes = right.with_max_y(lane.top() - LANE_GAP);
    let scroll = ui
        .allocate_new_ui(UiBuilder::new().max_rect(notes), |ui| {
            notes_area(app, ui, size, time)
        })
        .inner;
    app.piano.scroll_x = scroll;
    ui.allocate_new_ui(UiBuilder::new().max_rect(lane), |ui| {
        note_lane::show(app, ui, time.step_width, scroll)
    });
}

/// The keys, grid and notes, in a scrolling area; returns its sideways scroll.
fn notes_area(app: &mut FaderApp, ui: &mut egui::Ui, size: egui::Vec2, time: Timeline) -> f32 {
    let bars = time.bars;
    let (pattern, channel) = (app.view.pattern, app.view.selected);
    let step_width = time.step_width;
    let snap_unit = app.piano.unit();
    let total_ticks = bars * STEPS_PER_BAR * TICKS_PER_STEP;
    let mut scrolling = egui::ScrollArea::both()
        .id_salt("piano_notes")
        .auto_shrink([false, false]);
    if let Some(x) = app.piano.scroll_wanted.take() {
        scrolling = scrolling.horizontal_scroll_offset(x);
    }
    let roll = scrolling.show(ui, |ui| {
        let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
        let grid = Grid {
            origin: pos2(rect.left() + KEYS_WIDTH, rect.top()),
            step_width,
        };
        if response.hovered() {
            // Ctrl and the mouse wheel (or a pinch) zooms too.
            let pinch = ui.input(|i| i.zoom_delta());
            app.piano.zoom_by(pinch);
        }
        if !app.piano.scrolled_to_root {
            let root_row =
                Rect::from_min_size(pos2(rect.left(), grid.y(ROOT_NOTE)), vec2(1.0, KEY_HEIGHT));
            ui.scroll_to_rect(root_row, Some(egui::Align::Center));
            app.piano.scrolled_to_root = true;
        }
        let keys_left = ui.clip_rect().left().max(rect.left());
        let erasing = erase::interact(app, ui, &response, grid, keys_left);
        match app.piano.tool {
            _ if erasing => {}
            Tool::Paint => interact(app, ui, &response, grid, keys_left, total_ticks),
            Tool::Select => select::interact(app, ui, &response, grid, keys_left),
        }

        let painter = ui.painter_at(rect);
        let key = app.project.channel_key(channel);
        paint_grid(&painter, ui.clip_rect(), rect, grid, bars, snap_unit, key);
        paint_held_rows(&painter, rect, grid, &app.keys, channel);
        let colour = widgets::channel_colour(&app.project, channel);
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
            // Louder notes are brighter; slide notes are paler with a ramp.
            let colour = if note.slide {
                gauges::blend(theme::TEXT, colour, 0.5)
            } else {
                colour
            };
            let loudness = 0.45 + 0.55 * note.vel as f32 / 127.0;
            let fill = gauges::blend(colour, theme::WELL, loudness);
            painter.rect_filled(note_rect, theme::ROUNDING, fill);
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
        paint_keys(
            &painter,
            ui.clip_rect(),
            keys_left,
            grid,
            &app.keys,
            channel,
        );
    });
    roll.state.offset.x
}

/// A button in the select tools, greyed out when it can do nothing.
fn tool_button(ui: &mut egui::Ui, enabled: bool, label: &str, keys: &str) -> bool {
    ui.add_enabled(enabled, egui::Button::new(label).small())
        .on_hover_text(keys)
        .clicked()
}

/// The editing buttons for selected notes.
fn select_tools(app: &mut FaderApp, ui: &mut egui::Ui) {
    let state = &app.piano;
    let (some, pasteable) = (state.has_selection(), state.can_paste());
    let ctx = ui.ctx().clone();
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

/// A tool's name on the left of it.
fn tool_row(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    const LABEL: f32 = 40.0;
    ui.horizontal(|ui| {
        let height = ui.spacing().interact_size.y;
        let (rect, _) = ui.allocate_exact_size(vec2(LABEL, height), Sense::hover());
        ui.painter().text(
            rect.left_center(),
            Align2::LEFT_CENTER,
            label,
            theme::font(theme::BODY),
            theme::TEXT_DIM,
        );
        ui.spacing_mut().item_spacing.x = 3.0;
        add(ui);
    });
}

/// The tools beside the keys.
fn controls(app: &mut FaderApp, ui: &mut egui::Ui) {
    let name = app
        .project
        .channels
        .get(app.view.selected)
        .map_or("", |c| c.name.as_str());
    ui.add(egui::Label::new(RichText::new(name).size(theme::LARGE)).truncate());
    ui.add_space(2.0);
    tool_row(ui, "Tool", |ui| {
        let state = &mut app.piano;
        crate::widgets::pick_value(ui, &mut state.tool, Tool::Paint, "Paint").on_hover_text(
            "Click to add notes, drag to move or lengthen one. \
                 Hold Ctrl and drag across notes to delete them, or right-click one",
        );
        crate::widgets::pick_value(ui, &mut state.tool, Tool::Select, "Select").on_hover_text(
            "Drag a box or click notes (Shift adds), drag to move them together. \
                 Hold Ctrl and drag across notes to delete them",
        );
    });
    if app.piano.tool == Tool::Select {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            select_tools(app, ui);
        });
    }
    tool_row(ui, "Snap", |ui| {
        let state = &mut app.piano;
        let label = SNAPS.iter().find(|(parts, _)| *parts == state.snap);
        egui::ComboBox::from_id_salt("snap")
            .selected_text(label.map_or("", |(_, label)| label))
            .width(64.0)
            .show_ui(ui, |ui| {
                for (parts, label) in SNAPS {
                    widgets::pick_value(ui, &mut state.snap, parts, label);
                }
            })
            .response
            .on_hover_text("The smallest move and the shortest note. T is a triplet");
        widgets::toggle(ui, &mut state.slide, "Slide").on_hover_text(
            "New notes are slide notes: they glide the note already playing to their pitch. \
             Shift-click a note to switch it.",
        );
    });
    harmony_controls(app, ui);
    let state = &mut app.piano;
    tool_row(ui, "Zoom", |ui| {
        if ui
            .button("−")
            .on_hover_text("Or Ctrl and the wheel")
            .clicked()
        {
            state.zoom_by(1.0 / ZOOM_STEP);
        }
        if ui
            .button("+")
            .on_hover_text("Or Ctrl and the wheel")
            .clicked()
        {
            state.zoom_by(ZOOM_STEP);
        }
        widgets::toggle(ui, &mut state.fit, "Fit")
            .on_hover_text("Stretches the pattern to the window, as far as it stays usable");
    });
    tool_row(ui, "Lane", |ui| {
        for lane in Lane::ALL {
            widgets::pick_value(ui, &mut state.lane, lane, lane.label())
                .on_hover_text("What the lane under the notes sets for each note");
        }
    });
}

/// The song's key, keeping notes to it, and what the paint tool paints.
fn harmony_controls(app: &mut FaderApp, ui: &mut egui::Ui) {
    let mut fit = false;
    tool_row(ui, "Key", |ui| widgets::song_key(ui, &mut app.project));
    tool_row(ui, "Chord", |ui| {
        let chord = &mut app.piano.chord;
        egui::ComboBox::from_id_salt("chord")
            .selected_text(chord.map_or("Off", ChordKind::label))
            .width(86.0)
            .show_ui(ui, |ui| {
                widgets::pick_value(ui, chord, None, "Off");
                for kind in ChordKind::ALL {
                    widgets::pick_value(ui, chord, Some(kind), kind.label());
                }
            })
            .response
            .on_hover_text("Paint a whole chord with each click, up from the note clicked");
        let has_key = app.project.channel_key(app.view.selected).scale != Scale::Chromatic;
        fit = ui
            .add_enabled(has_key, egui::Button::new("Fit notes"))
            .on_hover_text(
                "Moves this channel's notes in this pattern to the nearest in the key, \
                 or only the selected ones",
            )
            .on_disabled_hover_text("Pick a scale first")
            .clicked();
    });
    if fit {
        select::fit_to_key(app);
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
    let key = app.project.channel_key(channel);
    let locked = app.project.locked_key(channel);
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
                    audition = state.painted(grid.pitch(point.y), locked, key);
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
                    audition = state.painted(grid.pitch(point.y), locked, key);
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
                        note.pitch = locked.nearest(pitch);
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

/// Lights the rows of the keys held down, across the notes.
fn paint_held_rows(painter: &egui::Painter, rect: Rect, grid: Grid, keys: &Keys, channel: usize) {
    for pitch in (LOWEST..=HIGHEST).filter(|&pitch| keys.lit(channel, pitch)) {
        let row = Rect::from_min_size(
            pos2(grid.origin.x, grid.y(pitch)),
            vec2(rect.right() - grid.origin.x, KEY_HEIGHT),
        );
        painter.rect_filled(row, 0.0, theme::SIGNAL.gamma_multiply(ROW_LIGHT));
    }
}

/// The keyboard down the left edge; it stays in view when scrolled sideways.
/// Keys held down are lit and named.
fn paint_keys(
    painter: &egui::Painter,
    clip: Rect,
    left: f32,
    grid: Grid,
    keys: &Keys,
    channel: usize,
) {
    for pitch in LOWEST..=HIGHEST {
        let top = grid.y(pitch);
        if top > clip.bottom() || top + KEY_HEIGHT < clip.top() {
            continue;
        }
        let key = Rect::from_min_size(pos2(left, top), vec2(KEYS_WIDTH, KEY_HEIGHT));
        let lit = keys.lit(channel, pitch);
        let fill = if lit {
            theme::SIGNAL
        } else if widgets::is_black_key(pitch) {
            theme::BLACK_KEY
        } else {
            theme::WHITE_KEY
        };
        painter.rect_filled(key, 0.0, fill);
        painter.rect_stroke(key, 0.0, theme::stroke(0.5, theme::GRID_STRONG));
        if lit || pitch % 12 == 0 {
            painter.text(
                key.right_center() - vec2(4.0, 0.0),
                Align2::RIGHT_CENTER,
                widgets::note_name(pitch),
                theme::font(theme::SMALL),
                theme::TEXT_ON,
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
    fn a_pattern_fits_the_window_until_it_is_zoomed_by_hand() {
        let mut state = PianoState::default();
        assert_eq!(state.step_width(32, 640.0), 20.0);
        assert_eq!(state.step_width(16, 5_000.0), STEP_WIDTH * MAX_FIT);
        assert_eq!(state.step_width(512, 640.0), STEP_WIDTH * MIN_ZOOM);
        state.step_width(32, 640.0);
        state.zoom_by(1.0);
        assert!(state.fit, "no zooming is not zooming");
        state.zoom_by(2.0);
        assert_eq!(state.step_width(32, 640.0), 40.0);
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
        let none = SongKey::default();
        let key = SongKey {
            root: 9,
            scale: Scale::Minor,
        };
        assert_eq!(state.painted(61, key, key), [60]);
        assert_eq!(state.painted(61, none, none), [61]);
        state.chord = Some(ChordKind::InKey);
        assert_eq!(state.painted(58, key, key), [57, 60, 64]);
        assert_eq!(state.painted(58, none, key)[0], 58);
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
