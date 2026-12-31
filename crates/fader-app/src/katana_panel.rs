//! The amp's own controls in the Record workspace: a Katana MkII's top
//! panel, which shows what the amp is set to and turns it, and its stored
//! presets. The amp's channel and bank buttons are left out, as the presets
//! are the same nine sounds, and so are its master and power control, which
//! cannot be read or turned over USB.
//!
//! The amp is the one that knows: what is drawn is read back from it, so
//! the panel follows its own knobs and its pedal too. Only a knob being
//! dragged is drawn where the pointer has it.

use crate::app::FaderApp;
use crate::gauges::{self, KnobLook};
use crate::theme;
use eframe::egui::{
    self, vec2, Align2, Button, Color32, Pos2, Rect, Response, RichText, Sense, Ui,
};
use fader_midi::katana::{
    AmpCommand, AmpEvent, Effect, KatanaLink, Knob, Light, Panel, Patch, AMP_TYPES, BLOCKS,
    KNOB_MAX, NAME_LEN, SLOT_LABELS,
};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The face is drawn on a sheet of this size and scaled to the window.
const SHEET: egui::Vec2 = vec2(1_216.0, 214.0);
const SCALE: std::ops::RangeInclusive<f32> = 0.7..=1.5;
const PRESET_ROW: f32 = 42.0;
/// Pixels of drag for a knob's whole travel, and steps per wheel notch.
const TRAVEL: f32 = 170.0;
const WHEEL_POINTS: f32 = 12.0;
/// A turned knob is drawn where it was put until the amp has caught up.
const CATCH_UP: Duration = Duration::from_millis(600);
/// An effect that is on without a knob position starts turning from here.
const MIDDLE: u8 = 50;

/// The effect buttons' own colours on the amp: each is a different effect.
const LED_GREEN: Color32 = Color32::from_rgb(0x5f, 0xe0, 0x5a);
const LED_RED: Color32 = Color32::from_rgb(0xff, 0x4a, 0x3d);
const LED_YELLOW: Color32 = Color32::from_rgb(0xff, 0xd8, 0x4e);

const NAMES: f32 = 54.0;
const ROW: f32 = 106.0;
const READING: f32 = 162.0;
const KNOB_RADIUS: f32 = 31.0;
const OUTER_RADIUS: f32 = 38.0;
const INNER_RADIUS: f32 = 20.0;

/// The panel while it is open.
pub struct AmpPanel {
    link: KatanaLink,
    panel: Option<Panel>,
    /// Why there is no amp.
    gone: String,
    turning: Option<Turning>,
    renaming: Option<String>,
    /// A save or its undoing is under way; it takes a few seconds, as the
    /// old preset is copied first and the new one checked.
    saving: bool,
}

struct Turning {
    knob: Knob,
    value: f32,
    at: Instant,
}

impl AmpPanel {
    fn open() -> Result<Self, String> {
        Ok(Self {
            link: KatanaLink::open(keep_copy)?,
            panel: None,
            gone: "looking for a Katana".into(),
            turning: None,
            renaming: None,
            saving: false,
        })
    }

    fn save(&mut self, command: AmpCommand) {
        self.saving = true;
        self.link.send(command);
    }

    fn pick_type(&mut self, kind: u8) {
        let Some(panel) = &mut self.panel else {
            return;
        };
        if panel.amp_type != kind {
            // Shown at once, so the next step counts from here.
            panel.amp_type = kind;
            self.link.send(AmpCommand::AmpType(kind));
        }
    }

    fn turn(&mut self, knob: Knob, value: f32) {
        let value = value.clamp(0.0, f32::from(KNOB_MAX));
        let before = self
            .turning
            .as_ref()
            .filter(|t| t.knob == knob)
            .map(|t| t.value.round() as u8);
        self.turning = Some(Turning {
            knob,
            value,
            at: Instant::now(),
        });
        let value = value.round() as u8;
        if before != Some(value) {
            self.link.send(AmpCommand::Turn(knob, value));
        }
    }
}

/// Where copies of replaced presets go.
fn copies_dir() -> Option<PathBuf> {
    let library = crate::config::home_library()?;
    Some(library.parent()?.join("Katana backups"))
}

/// Writes a preset about to be replaced to a file of its own.
fn keep_copy(slot: u8, name: &str, patch: &Patch) -> Result<(), String> {
    let folder = copies_dir().ok_or("there is no home folder")?;
    write_copy(&folder, slot, name, patch).map(|_| ())
}

fn write_copy(folder: &Path, slot: u8, name: &str, patch: &Patch) -> Result<PathBuf, String> {
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let blocks: serde_json::Map<String, serde_json::Value> = BLOCKS
        .iter()
        .zip(patch)
        .map(|((start, _), bytes)| {
            let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            (start.to_string(), hex.into())
        })
        .collect();
    let label = SLOT_LABELS[usize::from(slot)];
    let text = serde_json::json!({"channel": label, "name": name, "blocks": blocks});
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || " -".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let path = (1..)
        .map(|n| folder.join(format!("{label} {} {n:03}.json", safe.trim())))
        .find(|path| !path.exists())
        .ok_or("too many copies")?;
    let text = serde_json::to_string_pretty(&text).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

/// Keeps up with the amp while the guitar is on, in every workspace, and
/// lets go of it after.
pub fn listen(app: &mut FaderApp) {
    if app.guitar.is_none() || !app.config.amp_panel {
        app.amp_panel = None;
        return;
    }
    if app.amp_panel.is_none() {
        match AmpPanel::open() {
            Ok(amp) => app.amp_panel = Some(amp),
            Err(e) => {
                app.view.status = e;
                app.config.amp_panel = false;
            }
        }
    }
    if let Some(amp) = &mut app.amp_panel {
        take_news(amp, &mut app.view.status);
    }
}

pub fn panel(app: &mut FaderApp, ui: &mut Ui) {
    let Some(amp) = &mut app.amp_panel else {
        return;
    };
    let Some(panel) = amp.panel.clone() else {
        let text = format!("Katana panel: {}. It comes on by itself.", amp.gone);
        ui.label(RichText::new(text).color(theme::TEXT_DIM));
        return;
    };
    ui.horizontal(|ui| {
        ui.label(RichText::new("KATANA 100 MkII").size(theme::LARGE));
        ui.add_space(10.0);
        name_box(amp, &panel, ui);
        save_buttons(amp, &panel, ui);
    });
    ui.add_space(4.0);
    presets(amp, &panel, ui);
    ui.add_space(6.0);
    face(amp, &panel, ui);
}

fn take_news(amp: &mut AmpPanel, status: &mut String) {
    let news: Vec<AmpEvent> = amp.link.news().collect();
    for event in news {
        amp.saving &= matches!(event, AmpEvent::Panel(_));
        match event {
            AmpEvent::Panel(panel) => amp.panel = Some(*panel),
            AmpEvent::Gone(why) => {
                amp.gone = why;
                amp.panel = None;
                amp.turning = None;
                amp.renaming = None;
            }
            AmpEvent::Saved(slot) => {
                *status = format!(
                    "Saved on {}. Undo save puts the old preset back.",
                    SLOT_LABELS[usize::from(slot)]
                );
            }
            AmpEvent::SaveUndone(slot) => {
                *status = format!(
                    "{} is as it was before the save.",
                    SLOT_LABELS[usize::from(slot)]
                );
            }
            AmpEvent::Problem(what) => *status = what,
        }
    }
}

/// The stored presets, the one playing in amber.
fn presets(amp: &mut AmpPanel, panel: &Panel, ui: &mut Ui) {
    ui.horizontal(|ui| {
        const GAP: f32 = 3.0;
        ui.spacing_mut().item_spacing.x = GAP;
        let count = SLOT_LABELS.len() as f32;
        let width = ((ui.available_width() + GAP) / count - GAP).max(60.0);
        for (slot, label) in SLOT_LABELS.iter().enumerate() {
            let playing = usize::from(panel.slot) == slot;
            let name = match slot {
                0 => "Panel settings",
                _ if playing => panel.name.as_str(),
                _ => panel.names[slot].as_str(),
            };
            let star = if playing && panel.edited { " *" } else { "" };
            let tip = match slot {
                0 => "The panel's own settings, which the amp keeps as you change them".to_string(),
                _ if playing && panel.edited => {
                    format!(
                        "{name}: changed since it was stored. Click to go back to the stored one."
                    )
                }
                _ => format!("Play {name}"),
            };
            let (rect, button) = ui.allocate_exact_size(vec2(width, PRESET_ROW), Sense::click());
            let (fill, colour, dim) = if playing {
                (theme::ACCENT, theme::TEXT_ON, theme::TEXT_ON)
            } else if button.hovered() {
                (theme::EDGE, theme::TEXT, theme::TEXT_DIM)
            } else {
                (theme::RAISED, theme::TEXT, theme::TEXT_DIM)
            };
            ui.painter().rect_filled(rect, theme::ROUNDING, fill);
            // Its channel over its name, cut off where the button ends.
            let inside = rect.shrink2(vec2(9.0, 5.0));
            let painter = ui
                .painter()
                .with_clip_rect(inside.intersect(ui.clip_rect()));
            painter.text(
                inside.left_top(),
                Align2::LEFT_TOP,
                format!("{label}{star}"),
                theme::font(theme::SMALL),
                dim,
            );
            painter.text(
                inside.left_bottom(),
                Align2::LEFT_BOTTOM,
                name,
                theme::font(theme::BODY),
                colour,
            );
            if button.on_hover_text(tip).clicked() {
                amp.link.send(AmpCommand::Recall(slot as u8));
            }
        }
    });
}

fn name_box(amp: &mut AmpPanel, panel: &Panel, ui: &mut Ui) {
    let mut name = amp.renaming.clone().unwrap_or_else(|| panel.name.clone());
    let edit = egui::TextEdit::singleline(&mut name)
        .desired_width(150.0)
        .char_limit(NAME_LEN);
    let response = ui
        .add(edit)
        .on_hover_text("The name of this sound. Change it, press Enter, then save.");
    if response.has_focus() {
        amp.renaming = Some(name);
    } else if response.lost_focus() {
        amp.renaming = None;
        let left = ui.input(|i| i.key_pressed(egui::Key::Escape));
        if !left && name != panel.name {
            amp.link.send(AmpCommand::Rename(name));
        }
    }
}

fn save_buttons(amp: &mut AmpPanel, panel: &Panel, ui: &mut Ui) {
    if amp.saving {
        ui.add(egui::Spinner::new().size(16.0));
        ui.label("Saving on the amp…");
        return;
    }
    let current = SLOT_LABELS[usize::from(panel.slot)];
    if panel.slot != 0 {
        let button = Button::new(format!("Save {current}"));
        if ui
            .add_enabled(panel.edited, button)
            .on_hover_text("Stores the sound as it is now on this channel of the amp. The old one is copied to a file first.")
            .on_disabled_hover_text("Nothing has changed since it was stored")
            .clicked()
        {
            amp.save(AmpCommand::Save(panel.slot));
        }
    }
    ui.menu_button("Save to…", |ui| {
        ui.label(
            RichText::new("Replaces the preset on:")
                .color(theme::TEXT_DIM)
                .small(),
        );
        for (slot, label) in SLOT_LABELS.iter().enumerate().skip(1) {
            if ui
                .button(format!("{label}  {}", panel.names[slot]))
                .clicked()
            {
                amp.save(AmpCommand::Save(slot as u8));
                ui.close_menu();
            }
        }
    })
    .response
    .on_hover_text("Stores the sound as it is now on any channel. The preset it replaces is copied to a file first.");
    if let Some(slot) = panel.undo {
        let label = SLOT_LABELS[usize::from(slot)];
        if ui
            .button("Undo save")
            .on_hover_text(format!("Puts back the preset that was on {label}"))
            .clicked()
        {
            amp.save(AmpCommand::UndoSave);
        }
    }
}

/// The sheet's place on the screen.
struct Sheet {
    origin: Pos2,
    scale: f32,
}

impl Sheet {
    fn at(&self, x: f32, y: f32) -> Pos2 {
        self.origin + vec2(x, y) * self.scale
    }

    fn around(&self, x: f32, y: f32, width: f32, height: f32) -> Rect {
        Rect::from_center_size(self.at(x, y), vec2(width, height) * self.scale)
    }

    fn print(&self, ui: &Ui, x: f32, y: f32, text: &str, size: f32, colour: Color32) {
        self.print_from(ui, x, y, Align2::CENTER_CENTER, text, size, colour);
    }

    #[allow(clippy::too_many_arguments, reason = "each is one part of a label")]
    fn print_from(
        &self,
        ui: &Ui,
        x: f32,
        y: f32,
        align: Align2,
        text: &str,
        size: f32,
        colour: Color32,
    ) {
        let font = theme::font(size * self.scale);
        ui.painter().text(self.at(x, y), align, text, font, colour);
    }

    fn sense(&self, ui: &Ui, rect: Rect, id: &str, sense: Sense) -> Response {
        ui.interact(rect, ui.id().with(id), sense)
    }
}

fn face(amp: &mut AmpPanel, panel: &Panel, ui: &mut Ui) {
    let scale = (ui.available_width() / SHEET.x).clamp(*SCALE.start(), *SCALE.end());
    let (rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), SHEET.y * scale), Sense::hover());
    let sheet = Sheet {
        origin: rect.min,
        scale,
    };
    for (from, to, title) in [
        (0.0, 330.0, "Amplifier"),
        (338.0, 600.0, "Equalizer"),
        (608.0, 1_096.0, "Effects"),
        (1_104.0, 1_216.0, "Tone setting"),
    ] {
        let frame = Rect::from_min_max(sheet.at(from, 0.0), sheet.at(to, SHEET.y));
        ui.painter()
            .rect_filled(frame, theme::ROUNDING, theme::PANEL);
        let at = Align2::LEFT_CENTER;
        sheet.print_from(
            ui,
            from + 11.0,
            16.0,
            at,
            title,
            theme::SMALL,
            theme::TEXT_DIM,
        );
    }
    amp_type(amp, panel, &sheet, ui);
    for (knob, x, label) in [
        (Knob::Gain, 176.0, "Gain"),
        (Knob::Volume, 270.0, "Volume"),
        (Knob::Bass, 388.0, "Bass"),
        (Knob::Middle, 469.0, "Middle"),
        (Knob::Treble, 550.0, "Treble"),
        (Knob::Presence, 1_160.0, "Presence"),
    ] {
        sheet.print(ui, x, NAMES, label, theme::BODY, theme::TEXT);
        single_knob(amp, panel, &sheet, ui, knob, x);
    }
    effects(amp, panel, &sheet, ui);
}

/// The five amp types, from the top as they run around the amp's switch.
fn amp_type(amp: &mut AmpPanel, panel: &Panel, sheet: &Sheet, ui: &mut Ui) {
    const LINE: f32 = 25.0;
    for (kind, name) in AMP_TYPES.iter().enumerate() {
        let on = usize::from(panel.amp_type) == kind;
        let y = 42.0 + LINE * (AMP_TYPES.len() - 1 - kind) as f32;
        let row = Rect::from_min_max(sheet.at(6.0, y - 12.0), sheet.at(122.0, y + 12.0));
        let response = sheet.sense(ui, row, name, Sense::click());
        if response.hovered() {
            ui.painter()
                .rect_filled(row, theme::ROUNDING, theme::RAISED);
        }
        let (light, text) = if on {
            (theme::ACCENT, theme::TEXT)
        } else {
            (theme::LED_OFF, theme::TEXT_DIM)
        };
        led(sheet, ui, (18.0, y), light);
        sheet.print_from(ui, 32.0, y, Align2::LEFT_CENTER, name, theme::BODY, text);
        if response.clicked() {
            amp.pick_type(kind as u8);
        }
    }
    let y = 188.0;
    let row = Rect::from_min_max(sheet.at(6.0, y - 13.0), sheet.at(122.0, y + 13.0));
    let response = sheet
        .sense(ui, row, "variation", Sense::click())
        .on_hover_text("Switches to the other voice of this amp type");
    let light = if panel.variation {
        theme::ACCENT
    } else {
        theme::LED_OFF
    };
    let fill = if response.hovered() {
        theme::EDGE
    } else {
        theme::RAISED
    };
    ui.painter().rect_filled(row, theme::ROUNDING, fill);
    led(sheet, ui, (18.0, y), light);
    let at = Align2::LEFT_CENTER;
    sheet.print_from(ui, 32.0, y, at, "Variation", theme::BODY, theme::TEXT);
    if response.clicked() {
        amp.link.send(AmpCommand::Variation);
    }
}

fn single_knob(amp: &mut AmpPanel, panel: &Panel, sheet: &Sheet, ui: &mut Ui, knob: Knob, x: f32) {
    let rect = sheet.around(x, ROW, KNOB_RADIUS * 2.0, KNOB_RADIUS * 2.0);
    let response = sheet.sense(ui, rect, &format!("{knob:?}"), Sense::click_and_drag());
    let value = turned(amp, panel, ui, knob, &response);
    draw_knob(ui, rect, value, &response);
    reading(sheet, ui, x, value, true);
}

fn draw_knob(ui: &Ui, rect: Rect, value: Option<f32>, response: &Response) {
    let look = KnobLook {
        share: value.map(|v| v / f32::from(KNOB_MAX)),
        centred: false,
        colour: theme::TEXT,
        hovered: response.hovered() || response.dragged(),
    };
    gauges::paint_knob(ui.painter(), rect.center(), rect.width() / 2.0, &look);
}

/// Lets the pointer turn a knob, and says where it is now.
fn turned(
    amp: &mut AmpPanel,
    panel: &Panel,
    ui: &Ui,
    knob: Knob,
    response: &Response,
) -> Option<f32> {
    let here = |amp: &AmpPanel| {
        let turning = amp.turning.as_ref().filter(|t| t.knob == knob);
        turning
            .filter(|t| response.dragged() || t.at.elapsed() < CATCH_UP)
            .map(|t| t.value)
            .or_else(|| panel.knob(knob).map(f32::from))
    };
    let wheel = wheel(ui, response);
    let way = if response.dragged() {
        -response.drag_delta().y * f32::from(KNOB_MAX) / TRAVEL
    } else {
        wheel
    };
    if way != 0.0 {
        let from = here(amp).unwrap_or(f32::from(MIDDLE));
        amp.turn(knob, from + way);
    }
    here(amp)
}

/// Steps of the mouse wheel over something.
fn wheel(ui: &Ui, response: &Response) -> f32 {
    if !response.hovered() {
        return 0.0;
    }
    ui.input(|i| i.raw_scroll_delta.y) / WHEEL_POINTS
}

fn effects(amp: &mut AmpPanel, panel: &Panel, sheet: &Sheet, ui: &mut Ui) {
    // Two of the knobs are two in one, the first effect on the inside.
    for (x, inside, outside) in [
        (706.0, Effect::Booster, Some(Effect::Mod)),
        (884.0, Effect::Fx, Some(Effect::Delay)),
        (1_032.0, Effect::Reverb, None),
    ] {
        let apart = if outside.is_some() { 43.0 } else { 0.0 };
        effect_button(amp, panel, sheet, ui, inside, x - apart);
        let mut radius = KNOB_RADIUS;
        if let Some(outside) = outside {
            radius = INNER_RADIUS;
            effect_button(amp, panel, sheet, ui, outside, x + apart);
            // Outside first: the inside lies on top of it.
            let rect = sheet.around(x, ROW, OUTER_RADIUS * 2.0, OUTER_RADIUS * 2.0);
            let response = sheet
                .sense(ui, rect, outside.label(), Sense::click_and_drag())
                .on_hover_text(format!("{} (outer ring)", effect_name(outside)));
            let value = turned(amp, panel, ui, Knob::Effect(outside), &response);
            draw_knob(ui, rect, value, &response);
            let on = panel.light(outside) != Light::Off;
            reading(sheet, ui, x + apart, value, on);
        }
        let rect = sheet.around(x, ROW, radius * 2.0, radius * 2.0);
        let mut response = sheet.sense(ui, rect, inside.label(), Sense::click_and_drag());
        if outside.is_some() {
            // Keeps the two apart.
            ui.painter().circle_filled(
                rect.center(),
                rect.width() / 2.0 + 2.0 * sheet.scale,
                theme::PANEL,
            );
            response = response.on_hover_text(format!("{} (inner knob)", effect_name(inside)));
        }
        let value = turned(amp, panel, ui, Knob::Effect(inside), &response);
        draw_knob(ui, rect, value, &response);
        let on = panel.light(inside) != Light::Off;
        reading(sheet, ui, x - apart, value, on);
    }
    tap(amp, panel, sheet, ui);
}

fn effect_name(effect: Effect) -> &'static str {
    match effect {
        Effect::Booster => "Booster",
        Effect::Mod => "Mod",
        Effect::Fx => "FX",
        Effect::Delay => "Delay",
        Effect::Reverb => "Reverb",
    }
}

/// An effect's button, with its light, its name and which effect is on.
fn effect_button(
    amp: &mut AmpPanel,
    panel: &Panel,
    sheet: &Sheet,
    ui: &mut Ui,
    effect: Effect,
    x: f32,
) {
    let light = panel.light(effect);
    let rect = sheet.around(x, 48.0, 80.0, 26.0);
    let tip = format!(
        "{}: {}\nClick for the next colour, right-click to pick one or switch it off",
        effect_name(effect),
        panel.kind(effect, light)
    );
    let response = sheet
        .sense(
            ui,
            rect,
            &format!("{} button", effect.label()),
            Sense::click(),
        )
        .on_hover_text(tip);
    let fill = if response.hovered() {
        theme::EDGE
    } else {
        theme::RAISED
    };
    ui.painter().rect_filled(rect, theme::ROUNDING, fill);
    led(sheet, ui, (x - 28.0, 48.0), lamp(light));
    let at = Align2::LEFT_CENTER;
    let name = effect_name(effect);
    sheet.print_from(ui, x - 17.0, 48.0, at, name, theme::BODY, theme::TEXT);
    if light != Light::Off {
        let kind = panel.kind(effect, light);
        let room = sheet.around(x, 180.0, 84.0, 16.0);
        ui.painter().with_clip_rect(room).text(
            room.center(),
            Align2::CENTER_CENTER,
            kind,
            theme::font(theme::SMALL * sheet.scale),
            theme::TEXT_DIM,
        );
    }
    if response.clicked() {
        amp.link.send(AmpCommand::Press(effect));
    }
    response.context_menu(|ui| {
        for (choice, name) in Light::COLOURS
            .into_iter()
            .zip(["Green", "Red", "Yellow"])
            .chain([(Light::Off, "Off")])
        {
            let text = match choice {
                Light::Off => name.to_string(),
                colour => format!("{name}: {}", panel.kind(effect, colour)),
            };
            if crate::widgets::pick(ui, light == choice, text).clicked() {
                amp.link.send(AmpCommand::Pick(effect, choice));
                ui.close_menu();
            }
        }
    });
}

fn tap(amp: &mut AmpPanel, panel: &Panel, sheet: &Sheet, ui: &mut Ui) {
    // Blinks in time with the delay, as on the amp.
    let on = panel.light(Effect::Delay) != Light::Off && panel.delay_ms > 0 && {
        let time = ui.input(|i| i.time) * 1_000.0;
        (time / f64::from(panel.delay_ms)).fract() < 0.25
    };
    let rect = sheet.around(1_032.0, 201.0, 104.0, 22.0);
    let response = sheet
        .sense(ui, rect, "tap", Sense::click())
        .on_hover_text(format!(
            "Click twice in time to set the delay ({} ms now)",
            panel.delay_ms
        ));
    let fill = if response.hovered() {
        theme::EDGE
    } else {
        theme::RAISED
    };
    ui.painter().rect_filled(rect, theme::ROUNDING, fill);
    led(
        sheet,
        ui,
        (992.0, 201.0),
        if on { LED_RED } else { theme::LED_OFF },
    );
    let at = Align2::LEFT_CENTER;
    sheet.print_from(
        ui,
        1_004.0,
        201.0,
        at,
        "Tap delay",
        theme::BODY,
        theme::TEXT,
    );
    // On the press, not the release, or the time would be off.
    if response.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) {
        amp.link.send(AmpCommand::Tap);
    }
}

fn lamp(light: Light) -> Color32 {
    match light {
        Light::Off => theme::LED_OFF,
        Light::Green => LED_GREEN,
        Light::Red => LED_RED,
        Light::Yellow => LED_YELLOW,
    }
}

fn led(sheet: &Sheet, ui: &Ui, (x, y): (f32, f32), colour: Color32) {
    ui.painter()
        .circle_filled(sheet.at(x, y), 4.0 * sheet.scale, colour);
}

/// A knob's value under it, dimmed while its effect is off.
fn reading(sheet: &Sheet, ui: &Ui, x: f32, value: Option<f32>, on: bool) {
    let text = match value {
        _ if !on => "off".to_string(),
        Some(value) => format!("{value:.0}"),
        None => "on".to_string(),
    };
    let colour = if on { theme::TEXT } else { theme::TEXT_DIM };
    sheet.print(ui, x, READING, &text, theme::LARGE, colour);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaced_presets_are_written_whole_and_never_over_each_other() {
        let folder = std::env::temp_dir().join(format!("fader-katana-{}", std::process::id()));
        let patch: Patch = BLOCKS.iter().map(|(_, len)| vec![0x2a; *len]).collect();
        let first = write_copy(&folder, 1, "A/C: <30>", &patch).unwrap();
        let second = write_copy(&folder, 1, "A/C: <30>", &patch).unwrap();
        assert_ne!(first, second);
        assert_eq!(first.parent(), Some(folder.as_path()));
        assert_eq!(first.file_name().unwrap(), "A1 A_C_ _30_ 001.json");
        let text = std::fs::read_to_string(&first).unwrap();
        let back: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(back["name"], "A/C: <30>");
        assert_eq!(back["blocks"].as_object().unwrap().len(), BLOCKS.len());
        assert_eq!(back["blocks"]["1928"], "2a2a");
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
