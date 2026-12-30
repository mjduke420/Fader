//! The top bar (menus, transport, pattern picker, view toggles) and the
//! status bar at the bottom.

use crate::app::{FaderApp, TEMPLATES};
use crate::{theme, widgets};
use eframe::egui::{self, vec2, Button, RichText};
use fader_core::{Channel, MAX_BPM, MIN_BPM};
use fader_midi::PadMode;

/// Size of the Play, Rec and Mic buttons, and their text.
const TRANSPORT_BUTTON: [f32; 2] = [96.0, 38.0];
const TRANSPORT_TEXT: f32 = 20.0;
/// The PAT, SONG and LIVE buttons: as tall as the transport buttons.
const MODE_BUTTON: [f32; 2] = [62.0, 38.0];
const MODE_TEXT: f32 = 17.0;

/// Room on the left of a transport button for its drawn icon.
const ICON_SPACE: &str = "     ";
const ICON_RADIUS: f32 = 7.0;

/// The shapes drawn on transport buttons; the UI font has no such glyphs.
#[derive(Clone, Copy)]
enum Icon {
    Play,
    Stop,
    Record,
}

/// A large transport button with a drawn icon, lit while `on`.
fn transport_button(
    ui: &mut egui::Ui,
    icon: Icon,
    label: &str,
    colour: egui::Color32,
    on: bool,
) -> egui::Response {
    let text = RichText::new(format!("{ICON_SPACE}{label}"))
        .color(colour)
        .strong()
        .size(TRANSPORT_TEXT);
    let button = Button::new(text)
        .min_size(vec2(TRANSPORT_BUTTON[0], TRANSPORT_BUTTON[1]))
        .selected(on);
    let response = ui.add(button);
    let centre = egui::pos2(response.rect.left() + 20.0, response.rect.center().y);
    let r = ICON_RADIUS;
    let shape = match icon {
        Icon::Play => egui::Shape::convex_polygon(
            vec![
                centre + vec2(-r * 0.8, -r),
                centre + vec2(r, 0.0),
                centre + vec2(-r * 0.8, r),
            ],
            colour,
            egui::Stroke::NONE,
        ),
        Icon::Stop => egui::Shape::rect_filled(
            egui::Rect::from_center_size(centre, vec2(r * 1.7, r * 1.7)),
            2.0,
            colour,
        ),
        Icon::Record => egui::Shape::circle_filled(centre, r, colour),
    };
    ui.painter().add(shape);
    response
}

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
    let icon = if recording { Icon::Stop } else { Icon::Record };
    if transport_button(ui, icon, "Mic", colour, recording)
        .on_hover_text("Record your voice or an instrument from the audio input. Stopping saves the take to Recordings and opens it in the sample editor to chop.")
        .clicked()
    {
        app.toggle_audio_recording();
    }
    let testing = app.mic_test.as_ref().is_some_and(|test| !test.for_amp);
    // Its place goes to the time and level while recording.
    if !recording
        && ui
            .selectable_label(testing, "Test")
            .on_hover_text("Test the microphone: see its level and pick which one to use")
            .clicked()
    {
        app.toggle_mic_test();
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
            panels_menu(app, ui);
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

/// Starts a new song in a genre.
fn template_menu(app: &mut FaderApp, ui: &mut egui::Ui) {
    ui.menu_button("New from template", |ui| {
        for template in &TEMPLATES {
            if ui
                .button(template.name)
                .on_hover_text(template.tip)
                .clicked()
            {
                app.new_from_template(template);
                ui.close_menu();
            }
        }
    });
}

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
            if label == "New" {
                template_menu(app, ui);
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
        ui.menu_button("Drum kit", |ui| {
            for template in &TEMPLATES {
                if ui.button(template.name).clicked() {
                    app.add_drum_kit(template);
                    ui.close_menu();
                }
            }
        });
        if ui.button("Pattern").clicked() {
            app.view.pattern = app.project.add_pattern();
            ui.close_menu();
        }
    });
}

/// Opens the voice or the guitar strip; lit while it is open.
fn input_button(ui: &mut egui::Ui, label: &str, on: bool, colour: egui::Color32) -> egui::Response {
    let text = RichText::new(label).strong().size(MODE_TEXT).color(if on {
        egui::Color32::BLACK
    } else {
        theme::TEXT
    });
    let fill = if on { colour } else { theme::ROW_LIGHT };
    let size = vec2(MODE_BUTTON[0], MODE_BUTTON[1]);
    ui.add(Button::new(text).min_size(size).fill(fill))
}

fn transport(app: &mut FaderApp, ui: &mut egui::Ui) {
    let modes = [
        ("PAT", false, false, "Play the current pattern (L)"),
        ("SONG", true, false, "Play the playlist (L)"),
        (
            "LIVE",
            false,
            true,
            "Two decks: each plays whole patterns, blended with the crossfader",
        ),
    ];
    for (label, song, live, hint) in modes {
        let chosen = app.view.live == live && (live || app.view.song_mode == song);
        let text = RichText::new(label)
            .strong()
            .size(MODE_TEXT)
            .color(if chosen {
                egui::Color32::BLACK
            } else {
                theme::TEXT
            });
        let button = Button::new(text)
            .min_size(vec2(MODE_BUTTON[0], MODE_BUTTON[1]))
            .fill(if chosen {
                theme::ACCENT
            } else {
                theme::ROW_LIGHT
            });
        if ui.add(button).on_hover_text(hint).clicked() {
            app.view.song_mode = song;
            app.view.live = live;
        }
    }
    let playing = app.is_playing();
    let (icon, label, colour) = if playing {
        (Icon::Stop, "Stop", theme::ACCENT)
    } else {
        (Icon::Play, "Play", theme::PLAYHEAD)
    };
    if transport_button(ui, icon, label, colour, false)
        .on_hover_text("Space")
        .clicked()
    {
        app.toggle_play();
    }
    let colour = if app.view.recording {
        theme::RECORD
    } else {
        theme::TEXT_DIM
    };
    if transport_button(ui, Icon::Record, "Rec", colour, app.view.recording)
        .on_hover_text("Record: plays the pattern and puts pads and keys on the nearest step")
        .clicked()
    {
        app.toggle_record();
    }
    mic_button(app, ui);
    if input_button(ui, "Voice", app.voice.is_some(), theme::ACCENT)
        .on_hover_text("Sing along: pitch correction, a vocoder played from the keys, and recording your voice as a new pattern. Wear headphones, or the microphone will hear the speakers.")
        .clicked()
    {
        app.toggle_voice();
    }
    if input_button(ui, "Guitar", app.guitar.is_some(), crate::guitar::COLOUR)
        .on_hover_text(
            "Play your amp along with the music over USB, and record it in stereo as a new pattern",
        )
        .clicked()
    {
        app.toggle_guitar();
    }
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
    let picker = egui::ComboBox::from_id_salt("pattern_picker")
        .selected_text(current)
        .width(130.0)
        .show_ui(ui, |ui| {
            for (index, pattern) in app.project.patterns.iter().enumerate() {
                ui.selectable_value(&mut app.view.pattern, index, &pattern.name);
            }
        });
    picker.response.context_menu(|ui| {
        let pattern = app.view.pattern;
        if let Some(channel) = crate::app::edit_audio_menu(&app.project, ui, pattern) {
            app.edit_pattern_audio(pattern, channel);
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

/// Shows or hides each docked panel. Closed panels come back beside the
/// panel used last; drag a tab by its title to move it.
fn panels_menu(app: &mut FaderApp, ui: &mut egui::Ui) {
    ui.menu_button("Panels", |ui| {
        for panel in crate::dock::Panel::ALL {
            let key = match panel {
                crate::dock::Panel::Rack => "  F6",
                crate::dock::Panel::PianoRoll => "  F7",
                crate::dock::Panel::Mixer => "  F9",
                _ => "",
            };
            ui.checkbox(app.view.shown_mut(panel), format!("{}{key}", panel.title()));
        }
        ui.separator();
        if ui.button("Reset layout").clicked() {
            app.dock = crate::dock::default_layout();
            for panel in crate::dock::Panel::ALL {
                *app.view.shown_mut(panel) = true;
            }
            ui.close_menu();
        }
    });
}
