//! The top bar, the same in every workspace (menus, workspaces, transport)
//! and the status bar at the bottom.

use crate::app::{FaderApp, TEMPLATES};
use crate::workspace::{Source, Workspace};
use crate::{gauges, theme, widgets};
use eframe::egui::{self, pos2, vec2, Align2, Button, RichText, Sense};
use fader_core::{Channel, MAX_BPM, MIN_BPM, PPQ, TICKS_PER_BAR, TICKS_PER_STEP};
use fader_engine::TakeProgress;
use fader_midi::PadMode;
use std::sync::atomic::Ordering;

const HEIGHT: f32 = 48.0;
const STATUS_HEIGHT: f32 = 26.0;
const TRANSPORT_BUTTON: egui::Vec2 = vec2(78.0, 30.0);
const TAB_PADDING: f32 = 13.0;
/// Room for the longest place in a song, so nothing beside it moves.
const PLACE_WIDTH: f32 = 96.0;
const METER: egui::Vec2 = vec2(110.0, 6.0);

pub fn show(app: &mut FaderApp, ctx: &egui::Context) {
    let frame = egui::Frame::none()
        .fill(theme::SURFACE)
        .inner_margin(egui::Margin::symmetric(10.0, 0.0));
    egui::TopBottomPanel::top("toolbar")
        .exact_height(HEIGHT)
        .frame(frame)
        .show(ctx, |ui| {
            ui.horizontal_centered(|ui| {
                menus(app, ui);
                ui.add_space(10.0);
                tabs(app, ui);
                ui.add_space(14.0);
                transport(app, ui);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    gauges::level_bar(ui, app.peaks[0], METER);
                    ui.label(RichText::new("Master").color(theme::TEXT_DIM).small());
                    input_badge(app, ui);
                });
            });
        });
    let frame = egui::Frame::none()
        .fill(theme::SURFACE)
        .inner_margin(egui::Margin::symmetric(10.0, 0.0));
    egui::TopBottomPanel::bottom("status")
        .exact_height(STATUS_HEIGHT)
        .frame(frame)
        .show(ctx, |ui| {
            ui.horizontal_centered(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(&app.audio_status).color(theme::TEXT_DIM));
                    ui.separator();
                    ui.label(RichText::new(midi_summary(app)).color(theme::TEXT_DIM));
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(&app.view.status).truncate());
                    });
                });
            });
        });
}

/// The five workspaces, the one being used underlined.
fn tabs(app: &mut FaderApp, ui: &mut egui::Ui) {
    ui.spacing_mut().item_spacing.x = 0.0;
    for workspace in Workspace::ALL {
        let here = app.view.workspace == workspace;
        let galley = ui.painter().layout_no_wrap(
            workspace.label().to_string(),
            theme::font(theme::LARGE),
            egui::Color32::PLACEHOLDER,
        );
        let size = vec2(galley.size().x + 2.0 * TAB_PADDING, HEIGHT);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        let colour = if here || response.hovered() {
            theme::TEXT
        } else {
            theme::TEXT_DIM
        };
        let at = rect.center() - galley.size() / 2.0;
        ui.painter().galley(at, galley, colour);
        if here {
            let line = rect.with_min_y(rect.bottom() - 2.0);
            ui.painter().rect_filled(line, 0.0, theme::ACCENT);
        }
        if response.on_hover_text(workspace.tip()).clicked() {
            app.go(workspace);
        }
    }
    ui.spacing_mut().item_spacing.x = 6.0;
}

/// The shapes drawn on transport buttons; the typeface has no such glyphs.
#[derive(Clone, Copy)]
enum Icon {
    Play,
    Stop,
    Record,
}

fn transport_button(
    ui: &mut egui::Ui,
    icon: Icon,
    label: &str,
    fill: Option<egui::Color32>,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(TRANSPORT_BUTTON, Sense::click());
    let back = fill.unwrap_or(if response.hovered() {
        theme::EDGE
    } else {
        theme::RAISED
    });
    let painter = ui.painter();
    painter.rect_filled(rect, theme::ROUNDING, back);
    let centre = pos2(rect.left() + 17.0, rect.center().y);
    let shape = match icon {
        Icon::Play => egui::Shape::convex_polygon(
            vec![
                centre + vec2(-4.5, -6.0),
                centre + vec2(6.0, 0.0),
                centre + vec2(-4.5, 6.0),
            ],
            theme::TEXT,
            egui::Stroke::NONE,
        ),
        Icon::Stop => egui::Shape::rect_filled(
            egui::Rect::from_center_size(centre, vec2(10.0, 10.0)),
            0.0,
            theme::TEXT,
        ),
        Icon::Record => {
            let dot = if fill.is_some() {
                theme::TEXT
            } else {
                theme::RECORD
            };
            egui::Shape::circle_filled(centre, 5.0, dot)
        }
    };
    painter.add(shape);
    painter.text(
        pos2(rect.left() + 31.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        theme::font(theme::LARGE),
        theme::TEXT,
    );
    response
}

fn transport(app: &mut FaderApp, ui: &mut egui::Ui) {
    let playing = app.is_playing();
    let (icon, label) = if playing {
        (Icon::Stop, "Stop")
    } else {
        (Icon::Play, "Play")
    };
    if transport_button(ui, icon, label, None)
        .on_hover_text("Space")
        .clicked()
    {
        app.toggle_play();
    }
    let armed = app.view.recording.then_some(theme::RECORD);
    if transport_button(ui, Icon::Record, "Keys", armed)
        .on_hover_text("Records what you play on the keys and pads into the current pattern, on the nearest step. For voice and guitar, go to Record.")
        .clicked()
    {
        app.toggle_record();
    }
    ui.add_space(8.0);
    let (rect, _) = ui.allocate_exact_size(vec2(PLACE_WIDTH, HEIGHT), Sense::hover());
    let tick = if playing {
        app.shared.tick.load(Ordering::Relaxed)
    } else {
        0
    };
    ui.painter().text(
        rect.left_center(),
        Align2::LEFT_CENTER,
        place(tick),
        theme::font(theme::TITLE),
        if playing {
            theme::TEXT
        } else {
            theme::TEXT_DIM
        },
    );
    ui.add(
        egui::DragValue::new(&mut app.project.bpm)
            .range(MIN_BPM..=MAX_BPM)
            .speed(0.5)
            .fixed_decimals(0)
            .suffix(" bpm"),
    )
    .on_hover_text("Tempo: drag, or click to type");
    ui.add_space(8.0);
    ui.spacing_mut().item_spacing.x = 2.0;
    for source in Source::ALL {
        let chosen = app.view.source() == source;
        if widgets::pick(ui, chosen, source.label())
            .on_hover_text(source.tip())
            .clicked()
        {
            if source == Source::Decks {
                crate::live_control::fill_empty_decks(app);
            }
            app.view.set_source(source);
        }
    }
    ui.spacing_mut().item_spacing.x = 6.0;
}

/// Where the music is: bar, beat and step, each from 1.
fn place(tick: u32) -> String {
    let (bar, into) = (tick / TICKS_PER_BAR, tick % TICKS_PER_BAR);
    format!(
        "{}.{}.{}",
        bar + 1,
        into / PPQ + 1,
        into % PPQ / TICKS_PER_STEP + 1
    )
}

/// Shown while the microphone or the amp is on, so that it is never on out
/// of sight. Click it to go there.
fn input_badge(app: &mut FaderApp, ui: &mut egui::Ui) {
    let (name, level) = match (&app.voice, &app.guitar) {
        (Some(voice), _) => ("Voice on", voice.level()),
        (None, Some(guitar)) => ("Guitar on", guitar.level()),
        (None, None) => return,
    };
    let taking = app.shared.voice.take.progress() != TakeProgress::Idle;
    ui.separator();
    gauges::level_bar(ui, level, vec2(50.0, 6.0));
    let text = if taking {
        RichText::new(name).color(theme::TEXT)
    } else {
        RichText::new(name)
    };
    let mut button = Button::new(text);
    if taking {
        button = button.fill(theme::RECORD);
    }
    if ui
        .add(button)
        .on_hover_text("Your input is on. Click to go to it")
        .clicked()
    {
        app.go(Workspace::Record);
    }
}

/// What the controller's pads do. Shift with pads 1 to 3 picks it too.
pub fn pad_modes(app: &mut FaderApp, ui: &mut egui::Ui) {
    const SHORT: [&str; 3] = ["Rack", "Notes", "Steps"];
    ui.label(RichText::new("Pads").color(theme::TEXT_DIM));
    let current = app.pads.mode();
    for (index, (mode, short)) in PadMode::ALL.into_iter().zip(SHORT).enumerate() {
        let hint = format!("{} pads (Shift + pad {})", mode.label(), index + 1);
        if widgets::pick(ui, current == mode, short)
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
    // Words, not buttons: they matter less than everything beside them.
    ui.visuals_mut().widgets.inactive.weak_bg_fill = egui::Color32::TRANSPARENT;
    ui.spacing_mut().item_spacing.x = 0.0;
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
    ui.menu_button("Add", |ui| add_menu(app, ui));
    ui.menu_button("View", |ui| {
        ui.checkbox(&mut app.config.browser, "Sounds  F8");
        ui.checkbox(&mut app.view.show_flkey, "FLkey pads");
        ui.checkbox(&mut app.view.show_midi, "MIDI settings");
    });
    ui.visuals_mut().widgets.inactive.weak_bg_fill = theme::RAISED;
    ui.spacing_mut().item_spacing.x = 6.0;
}

/// Everything that can be added to the rack, and a new pattern.
pub fn add_menu(app: &mut FaderApp, ui: &mut egui::Ui) {
    if ui.button("Sample from a file…").clicked() {
        ui.close_menu();
        app.add_channel_from_file();
    }
    type Make = fn() -> Channel;
    let kinds: [(&str, Make); 3] = [
        ("Empty sampler", || Channel::sampler("Sampler", None)),
        ("Bass synth", || Channel::bass("Bass")),
        ("Synth", || Channel::synth("Synth")),
    ];
    for (label, make) in kinds {
        if ui.button(label).clicked() {
            app.view.selected = app.project.add_channel(make());
            app.go(Workspace::Write);
            ui.close_menu();
        }
    }
    ui.menu_button("Drum kit", |ui| {
        for template in &TEMPLATES {
            if ui.button(template.name).clicked() {
                app.add_drum_kit(template);
                ui.close_menu();
            }
        }
    });
    ui.separator();
    if ui.button("Pattern").clicked() {
        app.view.pattern = app.project.add_pattern();
        ui.close_menu();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_place_counts_bars_beats_and_steps_from_one() {
        assert_eq!(place(0), "1.1.1");
        assert_eq!(place(TICKS_PER_BAR - 1), "1.4.4");
        assert_eq!(place(2 * TICKS_PER_BAR + PPQ + TICKS_PER_STEP), "3.2.2");
    }
}
