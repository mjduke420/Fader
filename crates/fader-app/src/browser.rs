//! The sample browser: library folders on the left, with search.

use crate::app::FaderApp;
use crate::theme;
use eframe::egui::{self, RichText};
use fader_core::library::{self, Entry};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

const SEARCH_LIMIT: usize = 300;

#[derive(Default)]
pub struct BrowserState {
    query: String,
    searched: String,
    results: Vec<PathBuf>,
    /// Folder listings, read once when a folder is first opened.
    folders: HashMap<PathBuf, Rc<Vec<Entry>>>,
}

impl BrowserState {
    /// Forgets folder listings and search results, so new files show.
    pub fn refresh(&mut self) {
        self.folders.clear();
        self.searched.clear();
    }
}

enum Action {
    Edit(PathBuf),
    Preview(PathBuf),
    AddChannel(PathBuf),
    LoadIntoSelected(PathBuf),
    AddToPlaylist(PathBuf),
    SliceBreak(PathBuf),
    /// Move a recording, chop or chop folder to the system trash.
    Trash(PathBuf),
}

/// The sample browser as a docked panel.
pub fn panel(app: &mut FaderApp, ui: &mut egui::Ui) {
    let mut state = std::mem::take(&mut app.browser);
    let mut actions = Vec::new();
    let mut plugin_actions = Vec::new();
    {
        {
            ui.add(
                egui::TextEdit::singleline(&mut state.query)
                    .hint_text("Search samples")
                    .desired_width(f32::INFINITY),
            );
            ui.separator();
            egui::ScrollArea::vertical()
                .id_salt("browser")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    plugin_actions = crate::plugins::list(ui, &app.plugins);
                    if app.config.library_dirs.is_empty() {
                        ui.label("No sample folders yet.");
                        ui.label("Use File > Add sample folder.");
                    } else if state.query.trim().is_empty() {
                        for root in &app.config.library_dirs {
                            let name = root
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            folder(ui, &name, root, &mut state.folders, &mut actions);
                        }
                    } else {
                        if state.searched != state.query {
                            state.results = library::search(
                                &app.config.library_dirs,
                                &state.query,
                                SEARCH_LIMIT,
                            );
                            state.searched = state.query.clone();
                        }
                        if state.results.is_empty() {
                            ui.label("No samples match.");
                        }
                        for path in &state.results {
                            let name = path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            file(ui, &name, path, &mut actions);
                        }
                    }
                });
        }
    }
    app.browser = state;
    for pick in plugin_actions {
        crate::plugins::apply(app, pick);
    }
    for action in actions {
        match action {
            Action::Edit(path) => app.open_editor(&path),
            Action::Preview(path) => app.preview(&path),
            Action::AddChannel(path) => app.add_sampler_channel(&path),
            Action::LoadIntoSelected(path) => app.load_into_selected(&path),
            Action::AddToPlaylist(path) => app.place_audio_clip(&path, None),
            Action::SliceBreak(path) => app.slice_break(&path),
            Action::Trash(path) => app.trash_recording(&path),
        }
    }
}

fn folder(
    ui: &mut egui::Ui,
    name: &str,
    path: &Path,
    cache: &mut HashMap<PathBuf, Rc<Vec<Entry>>>,
    actions: &mut Vec<Action>,
) {
    let shown = egui::CollapsingHeader::new(name)
        .id_salt(path)
        .show(ui, |ui| {
            let entries = cache
                .entry(path.to_path_buf())
                .or_insert_with(|| Rc::new(library::list_dir(path)))
                .clone();
            if entries.is_empty() {
                ui.label(RichText::new("(no samples)").color(theme::TEXT_DIM));
            }
            for entry in entries.iter() {
                if entry.is_dir {
                    folder(ui, &entry.name, &entry.path, cache, actions);
                } else {
                    file(ui, &entry.name, &entry.path, actions);
                }
            }
        });
    // A folder of chops can go to the trash in one go.
    shown.header_response.context_menu(|ui| {
        trash_button(ui, path, "Move folder to trash", actions);
    });
}

/// Offers to trash `path` when it is one of Fader's own recordings or chops;
/// samples the user added are never offered. The check runs only while the
/// menu is open.
fn trash_button(ui: &mut egui::Ui, path: &Path, label: &str, actions: &mut Vec<Action>) {
    if !crate::app::is_removable_recording(path) {
        return;
    }
    ui.separator();
    let button = egui::Button::new(RichText::new(label).color(theme::RECORD));
    if ui
        .add(button)
        .on_hover_text("Recordings and chops only. Restore it from the system trash if needed.")
        .clicked()
    {
        actions.push(Action::Trash(path.to_path_buf()));
        ui.close_menu();
    }
}

/// A sample: click to hear it, double-click to add it as a channel, or drag
/// it onto the channel rack or the playlist.
fn file(ui: &mut egui::Ui, name: &str, path: &Path, actions: &mut Vec<Action>) {
    let response = ui
        .add(
            egui::Label::new(name)
                .truncate()
                .sense(egui::Sense::click_and_drag()),
        )
        .on_hover_text("Click to preview · double-click or drag to the channel rack to add · drag to the playlist to place it in the song");
    if response.drag_started() {
        egui::DragAndDrop::set_payload(ui.ctx(), path.to_path_buf());
    }
    if response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        egui::show_tooltip_at_pointer(
            ui.ctx(),
            ui.layer_id(),
            egui::Id::new("dragged_sample"),
            |ui| ui.label(name),
        );
    }
    if response.double_clicked() {
        actions.push(Action::AddChannel(path.to_path_buf()));
    } else if response.clicked() {
        actions.push(Action::Preview(path.to_path_buf()));
    }
    response.context_menu(|ui| {
        if ui.button("Add as new channel").clicked() {
            actions.push(Action::AddChannel(path.to_path_buf()));
            ui.close_menu();
        }
        if ui.button("Load into selected channel").clicked() {
            actions.push(Action::LoadIntoSelected(path.to_path_buf()));
            ui.close_menu();
        }
        if ui.button("Add to the playlist").clicked() {
            actions.push(Action::AddToPlaylist(path.to_path_buf()));
            ui.close_menu();
        }
        if ui
            .button("Slice break to a pattern")
            .on_hover_text(
                "Cuts a drum loop at its hits: a slice on each key, and a pattern that plays them",
            )
            .clicked()
        {
            actions.push(Action::SliceBreak(path.to_path_buf()));
            ui.close_menu();
        }
        if ui.button("Edit and chop…").clicked() {
            actions.push(Action::Edit(path.to_path_buf()));
            ui.close_menu();
        }
        trash_button(ui, path, "Move to trash", actions);
    });
}
