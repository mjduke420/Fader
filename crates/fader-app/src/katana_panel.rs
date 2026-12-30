//! The amp panel above the guitar strip: a Katana MkII's top panel, which
//! shows what the amp is set to and turns it, and its stored presets.
//!
//! The amp is the one that knows: what is drawn is read back from it, so
//! the panel follows its own knobs and its pedal too. Only a knob being
//! dragged is drawn where the pointer has it.

use crate::app::FaderApp;
use crate::{gauges, theme};
use eframe::egui::{
    self, pos2, vec2, Align2, Button, Color32, FontId, Mesh, Pos2, Rect, Response, RichText, Sense,
    Shape, Stroke, Ui,
};
use fader_midi::katana::{
    AmpCommand, AmpEvent, Effect, KatanaLink, Knob, Light, Panel, Patch, AMP_TYPES, BLOCKS,
    KNOB_MAX, NAME_LEN, SLOT_LABELS,
};
use std::f32::consts::{FRAC_PI_2, TAU};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The face is drawn on a sheet of this size and scaled to the window.
const SHEET: egui::Vec2 = vec2(1_240.0, 196.0);
const MAX_SCALE: f32 = 1.2;
const PRESET_ROW: f32 = 34.0;
/// Pixels of drag for a knob's whole travel, and steps per wheel notch.
const TRAVEL: f32 = 170.0;
const WHEEL_POINTS: f32 = 12.0;
const SWEEP: f32 = TAU * 0.78;
/// A turned knob is drawn where it was put until the amp has caught up.
const CATCH_UP: Duration = Duration::from_millis(600);
/// An effect that is on without a knob position starts turning from here.
const MIDDLE: u8 = 50;

const FACE: Color32 = Color32::from_rgb(0x1c, 0x1d, 0x20);
const FACE_EDGE: Color32 = Color32::from_rgb(0x3a, 0x3c, 0x42);
const PRINT: Color32 = Color32::from_rgb(0xdc, 0xde, 0xe2);
const PRINT_DIM: Color32 = Color32::from_rgb(0x86, 0x8a, 0x94);
const KNOB: Color32 = Color32::from_rgb(0x2b, 0x2d, 0x32);
const KNOB_RIM: Color32 = Color32::from_rgb(0x0c, 0x0d, 0x0f);
const LED_DARK: Color32 = Color32::from_rgb(0x3a, 0x2a, 0x2a);
const LED_RED: Color32 = Color32::from_rgb(0xff, 0x4a, 0x3d);
const LED_GREEN: Color32 = Color32::from_rgb(0x5f, 0xe0, 0x5a);
const LED_YELLOW: Color32 = Color32::from_rgb(0xff, 0xb8, 0x2e);

const ROW: f32 = 116.0;
const KNOB_RADIUS: f32 = 27.0;
const OUTER_RADIUS: f32 = 33.0;
const INNER_RADIUS: f32 = 19.0;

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

/// Shows the panel while the guitar is on, and lets go of the amp after.
pub fn show(app: &mut FaderApp, ctx: &egui::Context) {
    if app.guitar.is_none() || !app.config.amp_panel {
        app.amp_panel = None;
        return;
    }
    let mut amp = match app.amp_panel.take() {
        Some(amp) => amp,
        None => match AmpPanel::open() {
            Ok(amp) => amp,
            Err(e) => {
                app.view.status = e;
                app.config.amp_panel = false;
                return;
            }
        },
    };
    take_news(&mut amp, &mut app.view.status);
    egui::TopBottomPanel::bottom("amp_panel").show(ctx, |ui| {
        ui.add_space(4.0);
        presets(&mut amp, ui);
        ui.add_space(4.0);
        face(&mut amp, ui);
        ui.add_space(4.0);
    });
    app.amp_panel = Some(amp);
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

/// The stored presets, and saving.
fn presets(amp: &mut AmpPanel, ui: &mut Ui) {
    ui.horizontal(|ui| {
        ui.set_height(PRESET_ROW);
        ui.spacing_mut().item_spacing.x = 4.0;
        let Some(panel) = amp.panel.clone() else {
            let text = format!("Amp panel: {}. It comes on by itself.", amp.gone);
            ui.label(RichText::new(text).color(theme::TEXT_DIM));
            return;
        };
        const SAVING: f32 = 372.0;
        let count = SLOT_LABELS.len() as f32;
        let width = ((ui.available_width() - SAVING) / count - 4.0).max(60.0);
        for (slot, label) in SLOT_LABELS.iter().enumerate() {
            let playing = usize::from(panel.slot) == slot;
            let name = match slot {
                0 => "",
                _ if playing => panel.name.as_str(),
                _ => panel.names[slot].as_str(),
            };
            let star = if playing && panel.edited { " *" } else { "" };
            let colour = if playing { Color32::BLACK } else { theme::TEXT };
            let fill = if playing {
                crate::guitar::COLOUR
            } else {
                theme::ROW_LIGHT
            };
            let tip = match slot {
                0 => "The panel's own settings, which the amp keeps as you change them".to_string(),
                _ if playing && panel.edited => {
                    format!(
                        "{name}: changed since it was stored. Click to go back to the stored one."
                    )
                }
                _ => format!("Play {name}"),
            };
            let button = ui.add_sized([width, PRESET_ROW], Button::new("").fill(fill));
            // Its channel over its name, cut off where the button ends.
            let inside = button.rect.shrink(5.0);
            let painter = ui
                .painter()
                .with_clip_rect(inside.intersect(ui.clip_rect()));
            let font = FontId::proportional(12.0);
            let title = format!("{label}{star}");
            if name.is_empty() {
                painter.text(inside.center(), Align2::CENTER_CENTER, title, font, colour);
            } else {
                painter.text(inside.center_top(), Align2::CENTER_TOP, title, font, colour);
                let font = FontId::proportional(10.5);
                painter.text(
                    inside.center_bottom(),
                    Align2::CENTER_BOTTOM,
                    name,
                    font,
                    colour,
                );
            }
            if button.on_hover_text(tip).clicked() {
                amp.link.send(AmpCommand::Recall(slot as u8));
            }
        }
        ui.separator();
        name_box(amp, &panel, ui);
        save_buttons(amp, &panel, ui);
    });
}

fn name_box(amp: &mut AmpPanel, panel: &Panel, ui: &mut Ui) {
    let mut name = amp.renaming.clone().unwrap_or_else(|| panel.name.clone());
    let edit = egui::TextEdit::singleline(&mut name)
        .desired_width(116.0)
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
    /// Nothing can be turned while there is no amp.
    live: bool,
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
        let font = FontId::proportional(size * self.scale);
        ui.painter().text(self.at(x, y), align, text, font, colour);
    }

    fn sense(&self, ui: &Ui, rect: Rect, id: &str, sense: Sense) -> Response {
        let sense = if self.live { sense } else { Sense::hover() };
        ui.interact(rect, ui.id().with(id), sense)
    }
}

fn face(amp: &mut AmpPanel, ui: &mut Ui) {
    let scale = (ui.available_width() / SHEET.x).min(MAX_SCALE);
    let (rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), SHEET.y * scale), Sense::hover());
    let rect = Rect::from_center_size(rect.center(), SHEET * scale);
    let sheet = Sheet {
        origin: rect.min,
        scale,
        live: amp.panel.is_some(),
    };
    ui.painter().rect_filled(rect, 6.0 * scale, FACE);
    ui.painter()
        .rect_stroke(rect.shrink(0.5), 6.0 * scale, theme::stroke(1.0, FACE_EDGE));
    let panel = amp.panel.clone().unwrap_or_default();

    sheet.print(ui, 52.0, 60.0, "KATANA", 17.0, PRINT);
    sheet.print(ui, 52.0, 78.0, "100 MkII", 11.0, PRINT_DIM);
    for (from, to, title) in [
        (104.0, 398.0, "AMPLIFIER"),
        (406.0, 624.0, "EQUALIZER"),
        (632.0, 910.0, "EFFECTS"),
        (918.0, 1_232.0, "TONE SETTING"),
    ] {
        let frame = Rect::from_min_max(sheet.at(from, 8.0), sheet.at(to, 188.0));
        ui.painter()
            .rect_stroke(frame, 5.0 * scale, theme::stroke(1.0, FACE_EDGE));
        sheet.print(ui, (from + to) / 2.0, 19.0, title, 11.0, PRINT);
    }

    amp_type(amp, &panel, &sheet, ui);
    for (knob, x, label) in [
        (Knob::Gain, 274.0, "GAIN"),
        (Knob::Volume, 352.0, "VOLUME"),
        (Knob::Bass, 444.0, "BASS"),
        (Knob::Middle, 515.0, "MIDDLE"),
        (Knob::Treble, 586.0, "TREBLE"),
        (Knob::Presence, 966.0, "PRESENCE"),
    ] {
        sheet.print(ui, x, 72.0, label, 11.0, PRINT);
        single_knob(amp, &panel, &sheet, ui, knob, x);
    }
    effects(amp, &panel, &sheet, ui);
    channels(amp, &panel, &sheet, ui);
    fixed_controls(&sheet, ui);
}

fn amp_type(amp: &mut AmpPanel, panel: &Panel, sheet: &Sheet, ui: &mut Ui) {
    const X: f32 = 188.0;
    sheet.print(ui, X + 8.0, 72.0, "AMP TYPE", 11.0, PRINT);
    sheet.print_from(
        ui,
        174.0,
        46.0,
        Align2::RIGHT_CENTER,
        "VARIATION",
        9.5,
        PRINT,
    );
    let light = if panel.variation { LED_RED } else { LED_DARK };
    let tip = "Switches to the other voice of this amp type";
    if led_button(
        sheet,
        ui,
        "variation",
        (190.0, 46.0),
        light,
        panel.variation,
    )
    .on_hover_text(tip)
    .clicked()
    {
        amp.link.send(AmpCommand::Variation);
    }
    let last = AMP_TYPES.len() - 1;
    for (kind, name) in AMP_TYPES.iter().enumerate() {
        let on = sheet.live && usize::from(panel.amp_type) == kind;
        // The names run up the left side, as on the amp.
        let y = 158.0 - 19.0 * kind as f32;
        let x = 156.0 - 6.0 * (1.0 - ((kind as f32 - 2.0) / 2.0).powi(2));
        let colour = if on { PRINT } else { PRINT_DIM };
        sheet.print_from(ui, x - 7.0, y, Align2::RIGHT_CENTER, name, 9.0, colour);
        led(
            sheet,
            ui,
            (x, y),
            2.8,
            if on { LED_RED } else { LED_DARK },
            on,
        );
        let row = Rect::from_min_max(sheet.at(108.0, y - 9.0), sheet.at(x + 5.0, y + 9.0));
        if sheet.sense(ui, row, name, Sense::click()).clicked() {
            amp.pick_type(kind as u8);
        }
    }
    let rect = sheet.around(X + 10.0, ROW, KNOB_RADIUS * 2.0, KNOB_RADIUS * 2.0);
    let response = sheet.sense(ui, rect, "amp_type", Sense::click_and_drag());
    // Not `signum`: that makes 1 of nothing.
    let mut step = match wheel(ui, &response) {
        up if up > 0.0 => 1.0,
        down if down < 0.0 => -1.0,
        _ => 0.0,
    };
    if response.dragged() {
        let id = response.id.with("way");
        let way = ui.data(|d| d.get_temp::<f32>(id).unwrap_or(0.0)) - response.drag_delta().y;
        step = (way / (TRAVEL / 6.0)).trunc();
        ui.data_mut(|d| d.insert_temp(id, way - step * TRAVEL / 6.0));
    }
    if step != 0.0 {
        let kind = (f32::from(panel.amp_type) + step).clamp(0.0, last as f32);
        amp.pick_type(kind as u8);
    }
    // The five stops point at the five names.
    let share = f32::from(panel.amp_type) / last as f32;
    let angle = FRAC_PI_2 + 0.75 + share * (TAU / 2.0 - 1.1);
    draw_knob(
        ui,
        rect.center(),
        rect.width() / 2.0,
        angle,
        &response,
        true,
    );
}

fn single_knob(amp: &mut AmpPanel, panel: &Panel, sheet: &Sheet, ui: &mut Ui, knob: Knob, x: f32) {
    let rect = sheet.around(x, ROW, KNOB_RADIUS * 2.0, KNOB_RADIUS * 2.0);
    let response = sheet.sense(ui, rect, &format!("{knob:?}"), Sense::click_and_drag());
    let value = turned(amp, panel, ui, knob, &response);
    dial(sheet, ui, (x, ROW), KNOB_RADIUS);
    let pointer = value.unwrap_or(0.0);
    draw_knob(
        ui,
        rect.center(),
        rect.width() / 2.0,
        angle_of(pointer),
        &response,
        true,
    );
    reading(sheet, ui, x, 164.0, value, PRINT);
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
        (688.0, Effect::Booster, Some(Effect::Mod)),
        (786.0, Effect::Fx, Some(Effect::Delay)),
        (870.0, Effect::Reverb, None),
    ] {
        let apart = if outside.is_some() { 24.0 } else { 0.0 };
        effect_button(amp, panel, sheet, ui, inside, x - apart);
        if let Some(outside) = outside {
            effect_button(amp, panel, sheet, ui, outside, x + apart);
            // Outside first: the inside lies on top of it.
            let knob = Knob::Effect(outside);
            let size = OUTER_RADIUS * 2.0;
            let rect = sheet.around(x, ROW, size, size);
            let response = sheet
                .sense(ui, rect, outside.label(), Sense::click_and_drag())
                .on_hover_text(format!("{} (outer ring)", outside.label()));
            let value = turned(amp, panel, ui, knob, &response);
            dial(sheet, ui, (x, ROW), OUTER_RADIUS);
            draw_knob(
                ui,
                rect.center(),
                rect.width() / 2.0,
                angle_of(value.unwrap_or(0.0)),
                &response,
                value.is_some(),
            );
            reading(
                sheet,
                ui,
                x + apart,
                164.0,
                value,
                lamp(panel.light(outside)),
            );
        } else {
            dial(sheet, ui, (x, ROW), KNOB_RADIUS);
        }
        let radius = if outside.is_some() {
            INNER_RADIUS
        } else {
            KNOB_RADIUS
        };
        let rect = sheet.around(x, ROW, radius * 2.0, radius * 2.0);
        let mut response = sheet.sense(ui, rect, inside.label(), Sense::click_and_drag());
        if outside.is_some() {
            response = response.on_hover_text(format!("{} (inner knob)", inside.label()));
        }
        let value = turned(amp, panel, ui, Knob::Effect(inside), &response);
        draw_knob(
            ui,
            rect.center(),
            rect.width() / 2.0,
            angle_of(value.unwrap_or(0.0)),
            &response,
            value.is_some(),
        );
        reading(
            sheet,
            ui,
            x - apart,
            164.0,
            value,
            lamp(panel.light(inside)),
        );
    }
    tap(amp, panel, sheet, ui);
}

/// An effect's button, its name and which effect is on.
fn effect_button(
    amp: &mut AmpPanel,
    panel: &Panel,
    sheet: &Sheet,
    ui: &mut Ui,
    effect: Effect,
    x: f32,
) {
    let light = panel.light(effect);
    let on = light != Light::Off;
    sheet.print(ui, x, 50.0, effect.label(), 9.5, PRINT);
    let response = led_button(sheet, ui, effect.label(), (x, 35.0), lamp(light), on);
    if on {
        sheet.print(ui, x, 176.0, panel.kind(effect, light), 7.5, PRINT_DIM);
    }
    let tip = format!(
        "{}: {}\nClick for the next colour, right-click to pick one or switch it off",
        effect.label(),
        panel.kind(effect, light)
    );
    let response = response.on_hover_text(tip);
    if response.clicked() {
        amp.link.send(AmpCommand::Press(effect));
    }
    if !sheet.live {
        return;
    }
    response.context_menu(|ui| {
        for (choice, name) in Light::COLOURS
            .into_iter()
            .zip(["Green", "Red", "Yellow"])
            .chain([(Light::Off, "Off")])
        {
            let text = match choice {
                Light::Off => RichText::new(name),
                colour => RichText::new(format!("{name}: {}", panel.kind(effect, colour)))
                    .color(lamp(colour)),
            };
            if ui.selectable_label(light == choice, text).clicked() {
                amp.link.send(AmpCommand::Pick(effect, choice));
                ui.close_menu();
            }
        }
    });
}

fn tap(amp: &mut AmpPanel, panel: &Panel, sheet: &Sheet, ui: &mut Ui) {
    const X: f32 = 838.0;
    const Y: f32 = 153.0;
    // Blinks in time with the delay, as on the amp.
    let on = panel.light(Effect::Delay) != Light::Off && panel.delay_ms > 0 && {
        let time = ui.input(|i| i.time) * 1_000.0;
        (time / f64::from(panel.delay_ms)).fract() < 0.25
    };
    sheet.print(ui, X, Y - 11.0, "TAP", 9.0, PRINT);
    let colour = if on { LED_RED } else { LED_DARK };
    let tip = format!(
        "Click twice in time to set the delay ({} ms now)",
        panel.delay_ms
    );
    let response = led_button(sheet, ui, "tap", (X, Y), colour, on).on_hover_text(tip);
    // On the press, not the release, or the time would be off.
    if response.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) {
        amp.link.send(AmpCommand::Tap);
    }
}

fn channels(amp: &mut AmpPanel, panel: &Panel, sheet: &Sheet, ui: &mut Ui) {
    // The panel has no bank of its own; bank A is the one to start from.
    let bank = u8::from(panel.slot > 4);
    for channel in 1..=4u8 {
        let x = 940.0 + 42.0 * f32::from(channel - 1);
        let slot = channel + bank * 4;
        let on = sheet.live && panel.slot == slot;
        let label = format!("CH{channel}");
        sheet.print(ui, x, 36.0, &label, 9.5, PRINT);
        let colour = if on { LED_RED } else { LED_DARK };
        if bar_button(sheet, ui, &label, (x, 50.0), colour, on)
            .on_hover_text(SLOT_LABELS[usize::from(slot)])
            .clicked()
        {
            amp.link.send(AmpCommand::Recall(slot));
        }
    }
    let on = sheet.live && panel.slot == 0;
    sheet.print(ui, 1_112.0, 36.0, "PANEL", 9.5, PRINT);
    let colour = if on { LED_RED } else { LED_DARK };
    if bar_button(sheet, ui, "panel", (1_112.0, 50.0), colour, on)
        .on_hover_text("The panel's own settings")
        .clicked()
    {
        amp.link.send(AmpCommand::Recall(0));
    }
    for (this, name) in ["A", "B"].iter().enumerate() {
        let x = 1_170.0 + 30.0 * this as f32;
        let on = sheet.live && panel.slot != 0 && usize::from(bank) == this;
        sheet.print(ui, x, 36.0, &format!("BANK {name}"), 7.5, PRINT);
        let colour = if on { LED_GREEN } else { LED_DARK };
        if bar_button(sheet, ui, name, (x, 50.0), colour, on)
            .on_hover_text("The same channel in this bank. On the amp: hold PANEL.")
            .clicked()
        {
            let channel = (panel.slot.max(1) - 1) % 4 + 1;
            amp.link.send(AmpCommand::Recall(channel + this as u8 * 4));
        }
    }
}

/// The controls that only work on the amp itself.
fn fixed_controls(sheet: &Sheet, ui: &mut Ui) {
    let tip = "Only on the amp itself: it cannot be read or turned over USB";
    for (x, label, share) in [(1_058.0, "MASTER", 50.0), (1_160.0, "POWER CONTROL", 50.0)] {
        sheet.print(ui, x, 72.0, label, 11.0, PRINT_DIM);
        let rect = sheet.around(x, ROW, KNOB_RADIUS * 2.0, KNOB_RADIUS * 2.0);
        let response = ui
            .interact(rect, ui.id().with(label), Sense::hover())
            .on_hover_text(tip);
        let radius = rect.width() / 2.0;
        draw_knob(ui, rect.center(), radius, angle_of(share), &response, false);
        sheet.print(ui, x, 164.0, "on the amp", 8.5, PRINT_DIM);
    }
}

fn lamp(light: Light) -> Color32 {
    match light {
        Light::Off => LED_DARK,
        Light::Green => LED_GREEN,
        Light::Red => LED_RED,
        Light::Yellow => LED_YELLOW,
    }
}

fn led(sheet: &Sheet, ui: &Ui, (x, y): (f32, f32), radius: f32, colour: Color32, on: bool) {
    let centre = sheet.at(x, y);
    let radius = radius * sheet.scale;
    if on {
        let rect = Rect::from_center_size(centre, vec2(radius, radius) * 2.0);
        gauges::glow(ui.painter(), rect, radius, colour, 8.0);
    }
    ui.painter().circle_filled(centre, radius, colour);
}

/// A small round button with a light in it.
fn led_button(
    sheet: &Sheet,
    ui: &Ui,
    id: &str,
    (x, y): (f32, f32),
    colour: Color32,
    on: bool,
) -> Response {
    let rect = sheet.around(x, y, 20.0, 18.0);
    let response = sheet.sense(ui, rect, &format!("{id} button"), Sense::click());
    let rim = if response.hovered() && sheet.live {
        PRINT
    } else {
        FACE_EDGE
    };
    let radius = 7.0 * sheet.scale;
    ui.painter()
        .circle(sheet.at(x, y), radius, KNOB_RIM, theme::stroke(1.5, rim));
    led(sheet, ui, (x, y), 4.5, colour, on);
    response
}

/// One of the wide buttons under TONE SETTING.
fn bar_button(
    sheet: &Sheet,
    ui: &Ui,
    id: &str,
    (x, y): (f32, f32),
    colour: Color32,
    on: bool,
) -> Response {
    let rect = sheet.around(x, y, 26.0, 11.0);
    let response = sheet.sense(ui, rect.expand(3.0), &format!("{id} bar"), Sense::click());
    let rim = if response.hovered() && sheet.live {
        PRINT
    } else {
        FACE_EDGE
    };
    ui.painter()
        .rect(rect, 3.0, KNOB_RIM, theme::stroke(1.5, rim));
    let light = sheet.around(x, y, 14.0, 3.5);
    if on {
        gauges::glow(ui.painter(), light, 2.0, colour, 8.0);
    }
    ui.painter().rect_filled(light, 1.5, colour);
    response
}

/// Where a knob at `value` points: from bottom left, clockwise.
fn angle_of(value: f32) -> f32 {
    let start = FRAC_PI_2 + (TAU - SWEEP) / 2.0;
    start + value / f32::from(KNOB_MAX) * SWEEP
}

/// The marks around a knob.
fn dial(sheet: &Sheet, ui: &Ui, (x, y): (f32, f32), radius: f32) {
    for mark in 0..=10 {
        let angle = angle_of(mark as f32 * 10.0);
        let way = vec2(angle.cos(), angle.sin());
        let from = sheet.at(x, y) + way * (radius + 3.0) * sheet.scale;
        let long = if mark % 5 == 0 { 5.0 } else { 3.0 };
        let to = from + way * long * sheet.scale;
        ui.painter()
            .line_segment([from, to], Stroke::new(1.0_f32, PRINT_DIM));
    }
}

fn reading(sheet: &Sheet, ui: &Ui, x: f32, y: f32, value: Option<f32>, colour: Color32) {
    if !sheet.live {
        return;
    }
    let text = value.map_or("on".to_string(), |v| format!("{v:.0}"));
    let colour = if colour == LED_DARK {
        PRINT_DIM
    } else {
        colour
    };
    sheet.print(ui, x, y, &text, 10.5, colour);
}

/// A fluted black knob, pointing at `angle`; without a pointer when its
/// position is not known.
fn draw_knob(ui: &Ui, centre: Pos2, radius: f32, angle: f32, response: &Response, pointer: bool) {
    const POINTS: usize = 84;
    const FLUTES: f32 = 7.0;
    let body = if response.dragged() || (response.hovered() && response.sense.click) {
        Color32::from_rgb(0x38, 0x3b, 0x42)
    } else {
        KNOB
    };
    let edge: Vec<Pos2> = (0..POINTS)
        .map(|i| {
            let around = i as f32 / POINTS as f32 * TAU;
            // The flutes turn with the knob, a flat one under the pointer.
            let flute = ((around - angle) * FLUTES).cos().max(-0.6);
            let reach = radius * (0.95 + 0.05 * flute);
            centre + vec2(around.cos(), around.sin()) * reach
        })
        .collect();
    let mut fan = Mesh::default();
    fan.colored_vertex(centre, body);
    for point in &edge {
        fan.colored_vertex(*point, KNOB_RIM);
    }
    for i in 0..POINTS as u32 {
        fan.add_triangle(0, i + 1, (i + 1) % POINTS as u32 + 1);
    }
    let painter = ui.painter();
    painter.add(Shape::mesh(fan));
    painter.add(Shape::closed_line(edge, Stroke::new(1.0_f32, FACE_EDGE)));
    painter.circle_filled(centre, radius * 0.66, body);
    if pointer {
        let way: egui::Vec2 = vec2(angle.cos(), angle.sin());
        painter.line_segment(
            [
                pos2(centre.x, centre.y) + way * radius * 0.45,
                centre + way * radius * 0.92,
            ],
            Stroke::new((radius * 0.1).max(2.0), Color32::WHITE),
        );
    }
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

    #[test]
    fn a_knob_points_down_left_at_zero_and_up_in_the_middle() {
        let way = |value: f32| (angle_of(value).cos(), angle_of(value).sin());
        assert!(way(0.0).0 < 0.0 && way(0.0).1 > 0.0);
        assert!(way(50.0).0.abs() < 1e-3 && way(50.0).1 < 0.0);
        assert!(way(100.0).0 > 0.0 && way(100.0).1 > 0.0);
    }
}
