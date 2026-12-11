//! Recording from the microphone and the sample editor window.

use super::FaderApp;
use crate::config;
use crate::recorder::Recorder;
use crate::sample_editor::{EditorAction, SampleEditor};
use eframe::egui;
use fader_engine::Command;
use std::path::{Path, PathBuf};

/// Where takes are saved, inside the home sample library.
pub fn recordings_dir() -> Option<PathBuf> {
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

impl FaderApp {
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
            None => match Recorder::start() {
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
                self.view.status = format!("Saved {}{warning}", path.display());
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
                    self.view.show_rack = true;
                }
            }
        }
        if open {
            self.editor = Some(editor);
        }
    }
}
