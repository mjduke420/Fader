//! Recording from the microphone and the sample editor window.

use super::FaderApp;
use crate::config;
use crate::recorder::Recorder;
use crate::sample_editor::{EditorAction, Place, SampleEditor};
use crate::workspace::Workspace;
use eframe::egui;
use fader_core::audio_edit::{audio_path, Piece};
use fader_core::{library, Project};
use fader_engine::Command;
use std::ops::Range;
use std::path::{Path, PathBuf};

/// Where takes are saved, inside the home sample library.
pub(super) fn recordings_dir() -> Option<PathBuf> {
    config::home_library().map(|library| library.join("Recordings"))
}

/// Where chopped pieces are saved.
fn chops_dir() -> Option<PathBuf> {
    recordings_dir().map(|dir| dir.join("Chops"))
}

/// Whether a library file or folder is one of Fader's own recordings or
/// chops, which may be moved to the trash from the browser.
pub fn is_removable_recording(path: &Path) -> bool {
    let (Some(recordings), Some(chops)) = (recordings_dir(), chops_dir()) else {
        return false;
    };
    fader_core::library::removable(path, &recordings, &[chops])
}

/// The right-click entry that edits a pattern's recording; returns the
/// channel to edit. Asks which when the pattern plays several.
pub fn edit_audio_menu(project: &Project, ui: &mut egui::Ui, pattern: usize) -> Option<usize> {
    const LABEL: &str = "Edit audio (trim, chop)…";
    let mut picked = None;
    match project.audio_channels(pattern).as_slice() {
        [] => {
            ui.add_enabled(false, egui::Button::new(LABEL))
                .on_disabled_hover_text("This pattern plays no recording or sample");
        }
        [channel] => {
            if ui.button(LABEL).clicked() {
                picked = Some(*channel);
            }
        }
        channels => {
            ui.menu_button(LABEL, |ui| {
                for &channel in channels {
                    if ui.button(&project.channels[channel].name).clicked() {
                        picked = Some(channel);
                    }
                }
            });
        }
    }
    if picked.is_some() {
        ui.close_menu();
    }
    picked
}

/// Where a channel's recording plays, for the editor.
fn place_of(project: &Project, pattern: usize, channel: usize) -> Option<Place> {
    Some(Place {
        pattern,
        channel,
        path: audio_path(project.channels.get(channel)?)?.to_path_buf(),
        pattern_name: project.patterns.get(pattern)?.name.clone(),
        once: project.can_place_audio(pattern, channel),
    })
}

/// Makes a pattern play `parts` of the recording in `editor` in its place.
/// Returns what to tell the user; the project is unchanged on an error.
fn replace_parts(
    project: &mut Project,
    editor: &SampleEditor,
    place: &Place,
    parts: &[Range<usize>],
    from_top: bool,
    chops: &Path,
) -> Result<String, String> {
    const FULL: &str = "The project has no room for more channels.";
    let (pattern, channel) = (place.pattern, place.channel);
    let name = &place.pattern_name;
    let undo = "Ctrl+Z undoes it; the full take is kept.";
    let (total, rate) = editor.length();
    let Some(cuts) = project.place_audio(pattern, channel, parts, rate, total) else {
        let [path] = <[PathBuf; 1]>::try_from(editor.save_parts(parts, chops)?)
            .map_err(|_| "Select one part to keep.")?;
        project.swap_audio(pattern, channel, path).ok_or(FULL)?;
        return Ok(format!("Trimmed the sound in {name}. {undo}"));
    };
    let cuts: Vec<_> = cuts
        .into_iter()
        .filter(|cut| !editor.is_silent(&cut.frames))
        .collect();
    if cuts.is_empty() {
        return Err("There is no sound in that part of the pattern.".into());
    }
    if project.channels.len() + cuts.len() > fader_core::MAX_CHANNELS {
        return Err(FULL.into());
    }
    let frames: Vec<_> = cuts.iter().map(|cut| cut.frames.clone()).collect();
    let paths = editor.save_parts(&frames, chops)?;
    let chopped = parts.len() > 1;
    let old_name = project.channels[channel].name.clone();
    let pieces: Vec<Piece> = cuts
        .iter()
        .zip(paths)
        .map(|(cut, path)| Piece {
            name: match path.file_stem() {
                Some(stem) if chopped => stem.to_string_lossy().into_owned(),
                _ => old_name.clone(),
            },
            path,
            start: cut.start,
            len: cut.len,
        })
        .collect();
    project
        .replace_audio(pattern, channel, &pieces, from_top)
        .ok_or(FULL)?;
    Ok(if chopped {
        format!(
            "Chopped {name} into {} slices, each on its own channel. {undo}",
            pieces.len()
        )
    } else {
        format!("Trimmed {name}. {undo}")
    })
}

impl FaderApp {
    /// Opens the recording a channel plays in a pattern, to trim or chop it
    /// there.
    pub fn edit_pattern_audio(&mut self, pattern: usize, channel: usize) {
        let Some(place) = place_of(&self.project, pattern, channel) else {
            self.view.status = "That channel plays no recording or sample.".into();
            return;
        };
        let Some(file) = library::resolve_sample(&place.path, &self.config.library_dirs) else {
            self.view.status = format!("Sample not found: {}", place.path.display());
            return;
        };
        self.open_editor(&file);
        if let Some(editor) = self.editor.as_mut().filter(|e| e.path == file) {
            editor.place = Some(place);
        }
    }

    /// Puts parts of the recording being edited into its pattern. True when
    /// it is done with.
    fn replace_audio(
        &mut self,
        editor: &mut SampleEditor,
        parts: &[Range<usize>],
        from_top: bool,
        chops: &Path,
    ) -> bool {
        let Some(place) = editor.place.clone() else {
            return false;
        };
        // The project may have moved on while the editor was open.
        let now = place_of(&self.project, place.pattern, place.channel);
        let done = if now.as_ref() == Some(&place) {
            replace_parts(&mut self.project, editor, &place, parts, from_top, chops)
        } else {
            Err("The pattern has changed since. Close this and open it again.".into())
        };
        match done {
            Ok(message) => {
                self.view.status = message;
                self.view.pattern = place.pattern;
                self.go(Workspace::Write);
                self.browser.refresh();
                self.send(Command::StopPreview);
                true
            }
            Err(e) => {
                editor.say(e);
                false
            }
        }
    }

    /// Moves a recording, a chop, or a folder of chops to the system trash,
    /// so it can still be restored. Anything else in the library is refused.
    pub fn trash_recording(&mut self, path: &Path) {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !is_removable_recording(path) {
            self.view.status = format!("Only recordings and chops can be deleted ({name})");
            return;
        }
        self.view.status = match trash::delete(path) {
            Ok(()) => format!("Moved {name} to the trash"),
            Err(e) => format!("Could not delete {name}: {e}"),
        };
        self.browser.refresh();
    }

    pub fn is_recording_audio(&self) -> bool {
        self.recorder.is_some()
    }

    /// Starts recording from the microphone, or stops, saves the take and
    /// opens it in the sample editor.
    pub fn toggle_audio_recording(&mut self) {
        match self.recorder.take() {
            None => match Recorder::start(self.config.input.as_ref()) {
                Ok(recorder) => {
                    self.view.status = format!("Recording from {}…", recorder.device);
                    self.recorder = Some(recorder);
                }
                Err(e) => self.view.status = format!("Could not record: {e}"),
            },
            Some(recorder) => self.finish_take(recorder),
        }
    }

    fn finish_take(&mut self, recorder: Recorder) {
        let lost = recorder.dropped_audio();
        let silent = recorder.heard_nothing();
        let Some(folder) = recordings_dir() else {
            self.view.status = "No home folder to save the recording in.".into();
            return;
        };
        match recorder.finish(&folder) {
            Ok(path) => {
                self.browser.refresh();
                let warning = if lost {
                    " (some audio was lost: the app fell behind)"
                } else {
                    ""
                };
                self.view.status = if silent {
                    crate::mic_test::NOTHING_RECORDED.to_string()
                } else {
                    format!("Saved {}{warning}", path.display())
                };
                self.open_editor(&path);
            }
            Err(e) => self.view.status = format!("Recording not saved: {e}"),
        }
    }

    /// Moves recorded audio along; stops at the longest take.
    pub(super) fn poll_recorder(&mut self) {
        let full = self.recorder.as_mut().is_some_and(|r| !r.poll());
        if full {
            if let Some(recorder) = self.recorder.take() {
                self.finish_take(recorder);
            }
        }
    }

    /// Seconds recorded and the input level, while recording.
    pub fn recording_progress(&self) -> Option<(f32, f32)> {
        self.recorder.as_ref().map(|r| (r.seconds(), r.level()))
    }

    pub fn open_editor(&mut self, path: &Path) {
        match SampleEditor::open(path) {
            Ok(editor) => self.editor = Some(editor),
            Err(e) => self.view.status = e,
        }
    }

    pub(super) fn show_editor(&mut self, ctx: &egui::Context) {
        let Some(mut editor) = self.editor.take() else {
            return;
        };
        let Some(chops) = chops_dir() else {
            self.view.status = "No home folder to save chops in.".into();
            return;
        };
        let mut open = true;
        let mut actions = Vec::new();
        egui::Window::new("Sample editor")
            .open(&mut open)
            .default_width(760.0)
            .default_pos([260.0, 120.0])
            .show(ctx, |ui| actions = editor.show(ui, &chops));
        for action in actions {
            match action {
                EditorAction::Preview(sample) => self.send(Command::Preview(sample)),
                EditorAction::StopPreview => self.send(Command::StopPreview),
                EditorAction::Saved => self.browser.refresh(),
                EditorAction::AddChannels(paths) => {
                    for path in paths {
                        self.add_sampler_channel(&path);
                    }
                    self.go(Workspace::Write);
                }
                EditorAction::Break(slices) => {
                    let (total, rate) = editor.length();
                    let cuts: Vec<usize> = slices.iter().map(|s| s.start).collect();
                    let seconds = total as f64 / f64::from(rate.max(1));
                    self.add_break(&editor.path, &cuts, total, seconds);
                }
                EditorAction::Replace { parts, from_top } => {
                    if self.replace_audio(&mut editor, &parts, from_top, &chops) {
                        open = false;
                    }
                }
            }
        }
        if open {
            self.editor = Some(editor);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fader_core::singing::VocalPlace;
    use fader_engine::{chop, render_offline, write_wav, Sample, Snapshot};
    use std::sync::Arc;

    const RATE: u32 = 48_000;

    /// A folder of its own, removed again at the end.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("fader-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A one-bar vocal at 120 bpm: three words with gaps between them.
    fn sung(dir: &Path) -> (Project, Place, SampleEditor) {
        let word = |i: usize| {
            [6_000..22_000, 34_000..50_000, 60_000..88_000]
                .iter()
                .any(|w| w.contains(&i))
        };
        let audio: Vec<f32> = (0..96_000)
            .flat_map(|i| {
                let v = if word(i) {
                    (i as f32 * 0.05).sin() * 0.4
                } else {
                    0.0
                };
                [v, v]
            })
            .collect();
        let path = dir.join("Vocal 001.wav");
        write_wav(&path, &audio, RATE).unwrap();
        let mut project = Project::new();
        project.bpm = 120.0;
        let added = project
            .add_vocal("Vocal 001", path.clone(), 1, VocalPlace::Pattern)
            .unwrap();
        let place = place_of(&project, added.pattern, added.channel).unwrap();
        (project, place, SampleEditor::open(&path).unwrap())
    }

    fn heard(project: &Project, pattern: usize) -> Vec<f32> {
        let samples = project
            .channels
            .iter()
            .map(|c| audio_path(c).map(|p| Arc::new(Sample::load(p).unwrap())))
            .collect();
        render_offline(
            Snapshot::new(project.clone(), samples),
            RATE,
            false,
            pattern,
            0.2,
        )
    }

    #[test]
    fn a_chopped_vocal_sounds_as_it_did() {
        let dir = Scratch::new("chop-vocal");
        let (mut project, place, editor) = sung(&dir.0);
        let before = heard(&project, place.pattern);
        let take = Sample::load(&place.path).unwrap();
        let starts = chop::onsets(&take.data, RATE, 0..96_000, 0.5);
        let parts = chop::slices_at(&starts, 0..96_000);
        assert_eq!(parts.len(), 4, "silence, then three words");
        let said = replace_parts(&mut project, &editor, &place, &parts, false, &dir.0).unwrap();
        assert!(said.contains("into 3 slices"), "{said}");
        let after = heard(&project, place.pattern);
        // A word loses at most its first and last few milliseconds.
        let differ = before
            .iter()
            .zip(&after)
            .filter(|(a, b)| (*a - *b).abs() > 0.01);
        let ms = differ.count() as f32 / 2.0 / 48.0;
        assert!(ms < 20.0, "{ms} ms sound different");
        assert!(before.iter().any(|x| x.abs() > 0.1));
        assert!(place.path.is_file(), "the take is kept");
    }

    #[test]
    fn trimming_keeps_one_word_in_time_or_at_the_start() {
        let dir = Scratch::new("trim-vocal");
        let (project, place, editor) = sung(&dir.0);
        let loud = |audio: &[f32]| {
            let frames = chop::trimmed(audio, 0..audio.len() / 2, 0.05);
            (frames.start as i64, frames.end as i64)
        };
        for (from_top, expected) in [(false, 34_000), (true, 0)] {
            let mut project = project.clone();
            let part = std::slice::from_ref(&(34_000..50_000));
            replace_parts(&mut project, &editor, &place, part, from_top, &dir.0).unwrap();
            let (start, end) = loud(&heard(&project, place.pattern));
            assert!((start - expected).abs() < 480, "{start} for {expected}");
            assert!((end - start - 16_000).abs() < 480, "{} long", end - start);
            assert_eq!(project.channels[place.channel].name, "Vocal 001");
        }
    }

    #[test]
    fn a_silent_part_changes_nothing() {
        let dir = Scratch::new("trim-silence");
        let (mut project, place, editor) = sung(&dir.0);
        let before = project.clone();
        let part = std::slice::from_ref(&(24_000..30_000));
        let said = replace_parts(&mut project, &editor, &place, part, false, &dir.0);
        assert!(said.unwrap_err().contains("no sound"));
        assert!(project == before);
    }
}
