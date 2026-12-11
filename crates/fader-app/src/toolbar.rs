//! The top bar (menus, transport, pattern picker, view toggles) and the
//! status bar at the bottom.

use crate::app::FaderApp;
use crate::{theme, widgets};
use eframe::egui::{self, vec2, Button, RichText};
use fader_core::{Channel, MAX_BPM, MIN_BPM};
use fader_midi::PadMode;

/// Width of the input level meter beside the mic button.
const MIC_METER_WIDTH: f32 = 46.0;

/// Records the microphone to a new take, with time and level while it runs.
fn mic_button(app: &mut FaderApp, ui: &mut egui::Ui) {
    let recording = app.is_recording_audio();
    let colour = if recording {
        theme::RECORD
    } else {
        theme::TEXT_DIM
    };
    let label = if recording { "● Stop mic" } else { "● Mic" };
    let button = Button::new(RichText::new(label).color(colour).strong()).selected(recording);
    if ui
        .add(button)
        .on_hover_text("Record your voice or an instrument from the audio input. Stopping saves the take to Recordings and opens it in the sample editor to chop.")
        .clicked()
    {
        app.toggle_audio_recording();
    }
    if let Some((seconds, level)) = app.recording_progress() {
        ui.label(RichText::new(format!("{seconds:.1} s")).color(theme::RECORD));
        let (rect, _) = ui.allocate_exact_size(vec2(MIC_METER_WIDTH, 8.0), egui::Sense::hover());
        ui.painter().rect_filled(rect, 2.0, theme::WELL);
        let mut lit = rect;
        lit.set_width(rect.width() * level.clamp(0.0, 1.0));
        let colour = if level > 0.95 {
            theme::RECORD
        } else {
            theme::PLAYHEAD
        };
        ui.painter().rect_filled(lit, 2.0, colour);
    }
}

pub fn show(app: &mut FaderApp, ctx: &egui::Context) {
    egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
        ui.add_space(3.0);
        ui.horizontal(|ui| {
            menus(app, ui);
            ui.separator();
            transport(app, ui);
            ui.separator();
            pattern_picker(app, ui);
            ui.separator();
            ui.toggle_value(&mut app.view.show_rack, "Channel rack")
                .on_hover_text("F6");
            ui.toggle_value(&mut app.view.show_piano, "Piano roll")
                .on_hover_text("F7");
            ui.toggle_value(&mut app.view.show_mixer, "Mixer")
                .on_hover_text("F9");
            ui.toggle_value(&mut app.view.show_channel, "Channel");
            ui.toggle_value(&mut app.view.show_midi, "MIDI");
            ui.separator();
            pad_modes(app, ui);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                widgets::meter(ui, app.peaks[0], vec2(10.0, 22.0));
                ui.label(RichText::new("Master").color(theme::TEXT_DIM));
            });
        });
        ui.add_space(3.0);
    });
    egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
        ui.horizontal(|ui| {
            ui.label(&app.view.status);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(&app.audio_status).color(theme::TEXT_DIM));
                ui.separator();
                ui.label(RichText::new(midi_summary(app)).color(theme::TEXT_DIM));
            });
        });
    });
}

/// What the controller's pads do. Shift with pads 1 to 3 picks it too.
fn pad_modes(app: &mut FaderApp, ui: &mut egui::Ui) {
    const SHORT: [&str; 3] = ["Rack", "Inst", "Seq"];
    ui.label(RichText::new("Pads").color(theme::TEXT_DIM));
    let current = app.pads.mode();
    for (index, (mode, short)) in PadMode::ALL.into_iter().zip(SHORT).enumerate() {
        let hint = format!("{} pads (Shift + pad {})", mode.label(), index + 1);
        if ui
            .selectable_label(current == mode, short)
            .on_hover_text(hint)
            .clicked()
        {
            app.set_pad_mode(mode, false);
        }
    }
}

fn midi_summary(app: &FaderApp) -> String {
    if app.midi.has_flkey() {
        "FLkey connected".to_string()
    } else if app.midi.ports.is_empty() {
        "No MIDI device".to_string()
    } else {
        format!("MIDI: {}", app.midi.ports.join(", "))
    }
}

/// What a menu item does to the app.
type MenuAction = fn(&mut FaderApp);

fn menus(app: &mut FaderApp, ui: &mut egui::Ui) {
    ui.menu_button("File", |ui| {
        let mut action: Option<MenuAction> = None;
        let items: [(&str, MenuAction); 6] = [
            ("New", FaderApp::new_project),
            ("Open…", FaderApp::open),
            ("Save", FaderApp::save),
            ("Save as…", FaderApp::save_as),
            ("Export WAV or FLAC…", FaderApp::export_audio),
            ("Add sample folder…", FaderApp::add_library_folder),
        ];
        for (label, run) in items {
            if ui.button(label).clicked() {
                action = Some(run);
            }
        }
        if let Some(run) = action {
            ui.close_menu();
            run(app);
        }
    });
    ui.menu_button("Edit", |ui| {
        if ui.button("Undo").clicked() {
            app.undo();
            ui.close_menu();
        }
        if ui.button("Redo").clicked() {
            app.redo();
            ui.close_menu();
        }
    });
    ui.menu_button("Add", |ui| {
        if ui.button("Sampler channel").clicked() {
            app.view.selected = app.project.add_channel(Channel::sampler("Sampler", None));
            app.view.show_channel = true;
            ui.close_menu();
        }
        if ui.button("Bass synth").clicked() {
            app.view.selected = app.project.add_channel(Channel::bass("Bass"));
            app.view.show_channel = true;
            ui.close_menu();
        }
        if ui.button("Synth").clicked() {
            app.view.selected = app.project.add_channel(Channel::synth("Synth"));
            ui.close_menu();
        }
        if ui.button("Pattern").clicked() {
            app.view.pattern = app.project.add_pattern();
            ui.close_menu();
        }
    });
}

fn transport(app: &mut FaderApp, ui: &mut egui::Ui) {
    let modes = [
        ("PAT", false, false, "Play the current pattern (L)"),
        ("SONG", true, false, "Play the playlist (L)"),
        (
            "LIVE",
            false,
            true,
            "Each channel loops a pattern of its own; launch them from the Live window",
        ),
    ];
    for (label, song, live, hint) in modes {
        let chosen = app.view.live == live && (live || app.view.song_mode == song);
        if ui
            .selectable_label(chosen, label)
            .on_hover_text(hint)
            .clicked()
        {
            app.view.song_mode = song;
            app.view.live = live;
        }
    }
    let playing = app.is_playing();
    let (label, colour) = if playing {
        ("Stop", theme::ACCENT)
    } else {
        ("Play", theme::PLAYHEAD)
    };
    let play = Button::new(RichText::new(label).color(colour).strong()).min_size(vec2(48.0, 22.0));
    if ui.add(play).on_hover_text("Space").clicked() {
        app.toggle_play();
    }
    let colour = if app.view.recording {
        theme::RECORD
    } else {
        theme::TEXT_DIM
    };
    let record =
        Button::new(RichText::new("Rec").color(colour).strong()).selected(app.view.recording);
    if ui
        .add(record)
        .on_hover_text("Record: plays the pattern and puts pads and keys on the nearest step")
        .clicked()
    {
        app.toggle_record();
    }
    mic_button(app, ui);
    ui.add(
        egui::DragValue::new(&mut app.project.bpm)
            .range(MIN_BPM..=MAX_BPM)
            .speed(0.5)
            .fixed_decimals(0)
            .suffix(" bpm"),
    );
}

fn pattern_picker(app: &mut FaderApp, ui: &mut egui::Ui) {
    let current = app
        .project
        .patterns
        .get(app.view.pattern)
        .map(|p| p.name.clone())
        .unwrap_or_default();
    egui::ComboBox::from_id_salt("pattern_picker")
        .selected_text(current)
        .width(130.0)
        .show_ui(ui, |ui| {
            for (index, pattern) in app.project.patterns.iter().enumerate() {
                ui.selectable_value(&mut app.view.pattern, index, &pattern.name);
            }
        });
    if ui.button("+").on_hover_text("New pattern").clicked() {
        app.view.pattern = app.project.add_pattern();
    }
    let removable = app.project.patterns.len() > 1;
    if ui
        .add_enabled(removable, Button::new("−"))
        .on_hover_text("Delete this pattern")
        .clicked()
    {
        app.project.remove_pattern(app.view.pattern);
    }
}
