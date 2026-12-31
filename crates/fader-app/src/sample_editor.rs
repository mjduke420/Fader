//! The sample editor: see a recording's waveform, select part of it, slice
//! it by hand or where sounds start, and save the pieces as new samples
//! that go straight into the channel rack. Opened from a pattern, it can
//! also trim or chop the recording where it plays. The original file is
//! never changed.

use crate::theme;
use eframe::egui::{self, pos2, vec2, Color32, Rect, RichText, Sense, Stroke};
use fader_engine::{chop, write_wav, Sample};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const WAVE_HEIGHT: f32 = 180.0;
/// Most frames looked at per pixel column when drawing; enough for a
/// faithful outline without reading every frame of a long take.
const FRAMES_PER_COLUMN_LOOKED_AT: usize = 256;
/// Level below which "Trim to sound" treats audio as silence.
const TRIM_THRESHOLD: f32 = 0.02;
/// A slice that never gets louder than this has nothing in it.
const SILENCE: f32 = 0.002;
/// Peak that saved pieces are normalised to.
const NORMALIZE_PEAK: f32 = 0.89;
const MAX_SLICES: usize = 64;

/// What the editor asks the app to do.
pub enum EditorAction {
    Preview(Arc<Sample>),
    StopPreview,
    /// New sample files were written; the browser should show them.
    Saved,
    /// New files to add as channels in the rack.
    AddChannels(Vec<PathBuf>),
    /// One channel with these slices on its keys, and a pattern to play them.
    Break(Vec<Range<usize>>),
    /// Make the pattern it was opened from play these parts instead.
    Replace {
        parts: Vec<Range<usize>>,
        from_top: bool,
    },
}

/// Where in the project the recording being edited plays.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub pattern: usize,
    pub channel: usize,
    /// The file as the project names it, to tell if it has changed since.
    pub path: PathBuf,
    pub pattern_name: String,
    /// Its pieces can be put back in time: it plays once, forwards.
    pub once: bool,
}

pub struct SampleEditor {
    pub path: PathBuf,
    sample: Arc<Sample>,
    selection: Option<Range<usize>>,
    drag_from: Option<usize>,
    slices: Vec<Range<usize>>,
    slice_count: usize,
    sensitivity: f32,
    normalize: bool,
    name: String,
    message: String,
    /// The pattern it was opened from, if any.
    pub place: Option<Place>,
    /// Pieces put back start the pattern, rather than stay where they were.
    from_top: bool,
    /// Waveform outline, one (min, max) per pixel column, and its width.
    peaks: Vec<(f32, f32)>,
}

impl SampleEditor {
    pub fn open(path: &Path) -> Result<Self, String> {
        let sample = Sample::load(path)?;
        let name = safe_name(
            &path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
        );
        Ok(Self {
            path: path.to_path_buf(),
            sample: Arc::new(sample),
            selection: None,
            drag_from: None,
            slices: Vec::new(),
            slice_count: 8,
            sensitivity: 0.5,
            normalize: true,
            name,
            message: String::new(),
            place: None,
            from_top: false,
            peaks: Vec::new(),
        })
    }

    fn frames(&self) -> usize {
        self.sample.frames()
    }

    /// The selection, or the whole sample when nothing is selected.
    fn working_range(&self) -> Range<usize> {
        self.selection.clone().unwrap_or(0..self.frames())
    }

    fn piece(&self, range: Range<usize>) -> Arc<Sample> {
        Arc::new(Sample {
            data: chop::region(&self.sample.data, range),
            rate: self.sample.rate,
            stretch: 1.0,
        })
    }

    /// Draws the editor; returns what the app should do. `chops_root` is
    /// where saved pieces go (a folder per name is made inside it).
    pub fn show(&mut self, ui: &mut egui::Ui, chops_root: &Path) -> Vec<EditorAction> {
        let mut actions = Vec::new();
        self.header(ui);
        self.waveform(ui, &mut actions);
        ui.add_space(4.0);
        self.transport(ui, &mut actions);
        ui.separator();
        self.slicing(ui);
        ui.separator();
        if let Some(place) = self.place.clone() {
            self.replacing(ui, &place, &mut actions);
            ui.separator();
        }
        self.saving(ui, chops_root, &mut actions);
        if !self.message.is_empty() {
            ui.label(RichText::new(&self.message).color(theme::TEXT_DIM));
        }
        actions
    }

    fn header(&self, ui: &mut egui::Ui) {
        let seconds = |frames: usize| frames as f32 / self.sample.rate as f32;
        let file = self
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let selected = self
            .selection
            .as_ref()
            .map(|r| format!(" · selected {:.2} s", seconds(r.len())))
            .unwrap_or_default();
        ui.label(
            RichText::new(format!(
                "{file} · {:.2} s{selected}",
                seconds(self.frames())
            ))
            .color(theme::ACCENT),
        );
    }

    fn waveform(&mut self, ui: &mut egui::Ui, actions: &mut Vec<EditorAction>) {
        let width = ui.available_width().max(200.0);
        let (rect, response) =
            ui.allocate_exact_size(vec2(width, WAVE_HEIGHT), Sense::click_and_drag());
        let columns = rect.width() as usize;
        if self.peaks.len() != columns {
            self.peaks = peaks(&self.sample.data, columns);
        }
        let total = self.frames();
        let x_of = |frame: usize| rect.left() + frame as f32 / total.max(1) as f32 * rect.width();
        let frame_at = |x: f32| frame_at(x - rect.left(), rect.width(), total);

        if response.drag_started() {
            self.drag_from = response.interact_pointer_pos().map(|p| frame_at(p.x));
        }
        if let (Some(from), Some(pos)) = (self.drag_from, response.interact_pointer_pos()) {
            if response.dragged() {
                let to = frame_at(pos.x);
                self.selection = Some(from.min(to)..from.max(to)).filter(|r| !r.is_empty());
            }
        }
        if response.drag_stopped() {
            self.drag_from = None;
        }
        if response.clicked() {
            if let Some(pos) = response.interact_pointer_pos() {
                let at = frame_at(pos.x);
                let slice = self.slices.iter().find(|s| s.contains(&at)).cloned();
                if let Some(slice) = slice {
                    actions.push(EditorAction::Preview(self.piece(slice.clone())));
                    self.selection = Some(slice);
                } else {
                    self.selection = None;
                }
            }
        }

        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, crate::theme::ROUNDING, theme::WELL);
        for (i, slice) in self.slices.iter().enumerate() {
            let tint = if i % 2 == 0 {
                Color32::from_rgba_unmultiplied(0x7d, 0xe0, 0x6a, 18)
            } else {
                Color32::from_rgba_unmultiplied(0x7d, 0xe0, 0x6a, 34)
            };
            let area = Rect::from_x_y_ranges(x_of(slice.start)..=x_of(slice.end), rect.y_range());
            painter.rect_filled(area, 0.0, tint);
            painter.line_segment(
                [
                    pos2(area.left(), rect.top()),
                    pos2(area.left(), rect.bottom()),
                ],
                Stroke::new(1.0_f32, theme::PLAYHEAD),
            );
        }
        if let Some(selection) = &self.selection {
            let area =
                Rect::from_x_y_ranges(x_of(selection.start)..=x_of(selection.end), rect.y_range());
            painter.rect_filled(
                area,
                0.0,
                Color32::from_rgba_unmultiplied(0xff, 0x9a, 0x2e, 50),
            );
        }
        let middle = rect.center().y;
        let half = rect.height() * 0.48;
        for (column, (low, high)) in self.peaks.iter().enumerate() {
            let x = rect.left() + column as f32 + 0.5;
            painter.line_segment(
                [pos2(x, middle - high * half), pos2(x, middle - low * half)],
                Stroke::new(1.0_f32, theme::SIGNAL),
            );
        }
        response.on_hover_text("Drag to select · click a slice to hear it");
    }

    fn transport(&mut self, ui: &mut egui::Ui, actions: &mut Vec<EditorAction>) {
        ui.horizontal(|ui| {
            if ui.button("▶ All").clicked() {
                actions.push(EditorAction::Preview(Arc::clone(&self.sample)));
            }
            if ui
                .add_enabled(self.selection.is_some(), egui::Button::new("▶ Selection"))
                .clicked()
            {
                actions.push(EditorAction::Preview(self.piece(self.working_range())));
            }
            if ui.button("Stop").clicked() {
                actions.push(EditorAction::StopPreview);
            }
            ui.separator();
            if ui
                .button("Trim to sound")
                .on_hover_text("Shrink the selection (or the whole take) to where there is sound")
                .clicked()
            {
                let kept = chop::trimmed(&self.sample.data, self.working_range(), TRIM_THRESHOLD);
                self.selection = Some(kept).filter(|r| !r.is_empty());
            }
            if ui.button("Select all").clicked() {
                self.selection = Some(0..self.frames());
            }
        });
    }

    fn slicing(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Slices");
            ui.add(egui::DragValue::new(&mut self.slice_count).range(2..=MAX_SLICES));
            if ui
                .button("Split evenly")
                .on_hover_text("Cut the selection (or the whole take) into equal pieces")
                .clicked()
            {
                self.slices = chop::equal_slices(self.working_range(), self.slice_count);
                self.message = format!("{} slices.", self.slices.len());
            }
            ui.separator();
            ui.add(egui::Slider::new(&mut self.sensitivity, 0.0..=1.0).text("Sensitivity"));
            if ui
                .button("Auto-chop")
                .on_hover_text("Cut where each word or hit starts")
                .clicked()
            {
                let range = self.working_range();
                let starts = chop::onsets(
                    &self.sample.data,
                    self.sample.rate,
                    range.clone(),
                    self.sensitivity,
                );
                self.slices = chop::slices_at(&starts, range);
                self.slices.truncate(MAX_SLICES);
                self.message = format!("Found {} slices.", self.slices.len());
            }
            if ui.button("Clear").clicked() {
                self.slices.clear();
                self.message.clear();
            }
        });
    }

    /// Trims or chops the recording in the pattern it was opened from.
    fn replacing(&mut self, ui: &mut egui::Ui, place: &Place, actions: &mut Vec<EditorAction>) {
        ui.horizontal(|ui| {
            ui.label("Pattern");
            ui.label(RichText::new(&place.pattern_name).color(theme::ACCENT));
            if place.once {
                ui.checkbox(&mut self.from_top, "Move to the start")
                    .on_hover_text("Off: what is left plays exactly when you sang it. On: it starts the pattern, which gets shorter to fit");
            }
        });
        ui.horizontal(|ui| {
            let trim = egui::Button::new("Trim pattern to selection");
            let trim = ui
                .add_enabled(self.selection.is_some(), trim)
                .on_hover_text("The pattern plays only the selected part. Ctrl+Z undoes it")
                .on_disabled_hover_text("Drag across the waveform to select what to keep");
            let mut parts = None;
            if trim.clicked() {
                parts = self.selection.clone().map(|part| vec![part]);
            }
            let why = if place.once {
                "Use Split evenly or Auto-chop first"
            } else {
                "This sound plays more than once in the pattern, or not at all, so its slices have no one place. Use Save slices to rack"
            };
            let chop = egui::Button::new("Chop pattern into slices");
            let chop = ui
                .add_enabled(place.once && !self.slices.is_empty(), chop)
                .on_hover_text("Each slice gets a channel of its own in the pattern, to move, mute or delete. Ctrl+Z undoes it")
                .on_disabled_hover_text(why);
            if chop.clicked() {
                parts = Some(self.slices.clone());
            }
            if let Some(parts) = parts {
                let from_top = self.from_top;
                actions.push(EditorAction::Replace { parts, from_top });
            }
        });
    }

    /// The recording's frames and rate.
    pub fn length(&self) -> (usize, u32) {
        (self.frames(), self.sample.rate)
    }

    pub fn is_silent(&self, range: &Range<usize>) -> bool {
        chop::trimmed(&self.sample.data, range.clone(), SILENCE).is_empty()
    }

    /// Saves parts to put back into the pattern, at the level they have.
    pub fn save_parts(
        &self,
        parts: &[Range<usize>],
        chops_root: &Path,
    ) -> Result<Vec<PathBuf>, String> {
        let name = safe_name(&self.name);
        self.write_pieces(parts, &chops_root.join(&name), &name, false)
    }

    pub fn say(&mut self, message: String) {
        self.message = message;
    }

    fn saving(&mut self, ui: &mut egui::Ui, chops_root: &Path, actions: &mut Vec<EditorAction>) {
        ui.horizontal(|ui| {
            ui.label("Name");
            ui.add(egui::TextEdit::singleline(&mut self.name).desired_width(140.0));
            ui.checkbox(&mut self.normalize, "Normalise");
        });
        ui.horizontal(|ui| {
            let selection = self.selection.clone();
            if ui
                .add_enabled(
                    selection.is_some(),
                    egui::Button::new("Save selection to rack"),
                )
                .clicked()
            {
                if let Some(range) = selection {
                    self.save(&[range], chops_root, actions);
                }
            }
            let slices = self.slices.clone();
            if ui
                .add_enabled(!slices.is_empty(), egui::Button::new("Save slices to rack"))
                .on_hover_text("Each slice becomes a sample and a channel, ready for the pads")
                .clicked()
            {
                self.save(&slices, chops_root, actions);
            }
            if ui
                .add_enabled(
                    !slices.is_empty(),
                    egui::Button::new("Slices to one channel"),
                )
                .on_hover_text(
                    "For a drum break: a slice on each key, and a pattern that plays them",
                )
                .clicked()
            {
                actions.push(EditorAction::Break(slices));
            }
        });
    }

    fn save(
        &mut self,
        ranges: &[Range<usize>],
        chops_root: &Path,
        actions: &mut Vec<EditorAction>,
    ) {
        let name = safe_name(&self.name);
        let folder = chops_root.join(&name);
        match self.write_pieces(ranges, &folder, &name, self.normalize) {
            Ok(paths) => {
                self.message = format!("Saved {} to {}.", paths.len(), folder.display());
                actions.push(EditorAction::Saved);
                actions.push(EditorAction::AddChannels(paths));
            }
            Err(e) => self.message = e,
        }
    }

    fn write_pieces(
        &self,
        ranges: &[Range<usize>],
        folder: &Path,
        name: &str,
        normalize: bool,
    ) -> Result<Vec<PathBuf>, String> {
        std::fs::create_dir_all(folder)
            .map_err(|e| format!("could not create {}: {e}", folder.display()))?;
        let mut written = Vec::with_capacity(ranges.len());
        for range in ranges {
            let piece = chop::region(&self.sample.data, range.clone());
            let piece = if normalize {
                chop::normalized(&piece, NORMALIZE_PEAK)
            } else {
                piece
            };
            let piece = chop::with_edge_fades(&piece, self.sample.rate);
            let path = next_piece_path(folder, name);
            write_wav(&path, &piece, self.sample.rate)?;
            written.push(path);
        }
        Ok(written)
    }
}

/// One (min, max) of the mono signal per column, for drawing.
pub fn peaks(data: &[f32], columns: usize) -> Vec<(f32, f32)> {
    let total = data.len() / 2;
    if columns == 0 || total == 0 {
        return vec![(0.0, 0.0); columns];
    }
    (0..columns)
        .map(|column| {
            let start = column * total / columns;
            let end = ((column + 1) * total / columns).max(start + 1).min(total);
            let stride = ((end - start) / FRAMES_PER_COLUMN_LOOKED_AT).max(1);
            (start..end)
                .step_by(stride)
                .map(|i| (data[i * 2] + data[i * 2 + 1]) * 0.5)
                .fold((0.0f32, 0.0f32), |(lo, hi), v| (lo.min(v), hi.max(v)))
        })
        .collect()
}

/// The frame under a point `x` pixels into a waveform `width` wide.
pub fn frame_at(x: f32, width: f32, total: usize) -> usize {
    let fraction = (x / width.max(1.0)).clamp(0.0, 1.0);
    ((fraction * total as f32) as usize).min(total)
}

/// A name safe to use as a file and folder name.
pub fn safe_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "Chop".to_string()
    } else {
        trimmed.chars().take(48).collect()
    }
}

/// The first `<name> NN.wav` in `folder` not taken yet.
pub fn next_piece_path(folder: &Path, name: &str) -> PathBuf {
    (1..)
        .map(|n| folder.join(format!("{name} {n:02}.wav")))
        .find(|path| !path.exists())
        .unwrap_or_else(|| folder.join(format!("{name}.wav")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peaks_outline_the_wave_in_each_column() {
        let data: Vec<f32> = (0..1_000)
            .flat_map(|i| {
                let v = if i < 500 { 0.5 } else { -0.25 };
                [v, v]
            })
            .collect();
        let outline = peaks(&data, 2);
        assert_eq!(outline, vec![(0.0, 0.5), (-0.25, 0.0)]);
        assert_eq!(peaks(&[], 3), vec![(0.0, 0.0); 3]);
    }

    #[test]
    fn pointer_positions_map_to_frames_within_the_sample() {
        assert_eq!(frame_at(50.0, 100.0, 1_000), 500);
        assert_eq!(frame_at(-10.0, 100.0, 1_000), 0);
        assert_eq!(frame_at(500.0, 100.0, 1_000), 1_000);
    }

    #[test]
    fn names_lose_path_characters() {
        assert_eq!(safe_name("../../etc/passwd"), "etcpasswd");
        assert_eq!(safe_name("  My vox_take-2 "), "My vox_take-2");
        assert_eq!(safe_name("///"), "Chop");
    }

    #[test]
    fn saved_pieces_are_faded_normalised_numbered_and_loadable() {
        let dir = std::env::temp_dir().join(format!("fader-chops-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let take = dir.join("Take 001.wav");
        std::fs::create_dir_all(&dir).expect("dir");
        let tone: Vec<f32> = (0..48_000)
            .flat_map(|i| {
                let v = (i as f32 * 0.03).sin() * 0.2;
                [v, v]
            })
            .collect();
        write_wav(&take, &tone, 48_000).expect("take");
        let editor = SampleEditor::open(&take).expect("opens");
        let ranges = chop::equal_slices(0..48_000, 3);
        let paths = editor
            .write_pieces(&ranges, &dir.join("Vox"), "Vox", true)
            .expect("writes");
        assert_eq!(paths.len(), 3);
        assert!(paths[2].ends_with("Vox/Vox 03.wav"));
        let piece = Sample::load(&paths[1]).expect("loads");
        assert_eq!(piece.frames(), 16_000);
        let peak = piece.data.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(peak > 0.85, "not normalised: {peak}");
        assert!(piece.data[0].abs() < 1e-3, "no fade in");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
