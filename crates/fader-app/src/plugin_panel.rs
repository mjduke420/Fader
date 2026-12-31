//! A plugin channel's settings: its ready-made sounds and its controls. The
//! plugin's own window is not shown yet, so everything is reached from here.

use crate::plugin_rack::{PluginRack, Running};
use crate::theme;
use eframe::egui::{self, RichText};
use fader_core::PluginParams;
use fader_plugin::{Param, Sound};

const LIST_HEIGHT: f32 = 170.0;
const ROW: f32 = 18.0;
/// A panel at least this wide shows sounds and controls side by side.
const SIDE_BY_SIDE: f32 = 520.0;

/// What is typed and chosen in the panel.
#[derive(Default)]
pub struct PanelView {
    sound_query: String,
    /// The kind of sound listed; every kind if none.
    kind: Option<String>,
    /// The sound picked last, as several can share a name.
    chosen: Option<Sound>,
    control_query: String,
    /// The part of the plugin whose controls are shown; the first if none.
    group: Option<String>,
    /// The plugin the choices above were made for.
    shown: String,
}

fn heading(ui: &mut egui::Ui, text: String) {
    ui.label(RichText::new(text).color(theme::TEXT_DIM).small());
}

/// Whether every word typed is somewhere in `texts`.
fn matches(query: &str, texts: [&str; 2]) -> bool {
    let all = texts.join(" ").to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|word| all.contains(word))
}

/// The kind of sound, such as `Basses`: the innermost folder it is in, as
/// the outer ones are often who made it.
fn kind(sound: &Sound) -> &str {
    let folders = sound.category.rsplit(" / ");
    folders.into_iter().next().unwrap_or_default()
}

/// Where the current sound is in the list: the very one picked, or the first
/// by its name in a project opened since.
fn place(shown: &[&Sound], chosen: Option<&Sound>, current: &str) -> Option<usize> {
    let chosen = chosen.filter(|c| c.name == current);
    match chosen {
        Some(chosen) => shown.iter().position(|s| *s == chosen),
        None => shown.iter().position(|s| s.name == current),
    }
}

/// The sounds that match what is typed, of the chosen kind if any.
fn matching<'a>(sounds: &'a [Sound], query: &str, wanted: Option<&str>) -> Vec<&'a Sound> {
    sounds
        .iter()
        .filter(|s| wanted.is_none_or(|k| kind(s) == k))
        .filter(|s| matches(query, [&s.name, &s.category]))
        .collect()
}

/// The controls to list: a search looks through all of them, otherwise only
/// one part of the plugin is shown.
fn listed(params: &[Param], query: &str, group: &str) -> Vec<usize> {
    let searching = !query.trim().is_empty();
    (0..params.len())
        .filter(|&i| {
            let p = &params[i];
            if searching {
                matches(query, [&p.name, &p.group])
            } else {
                p.group == group
            }
        })
        .collect()
}

/// Each different text once, in the order they first come.
fn distinct<'a>(texts: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    let mut seen = std::collections::HashSet::new();
    texts.filter(|t| seen.insert(*t)).collect()
}

/// Draws the panel; returns an error for the status line.
pub fn show(ui: &mut egui::Ui, params: &PluginParams, rack: &mut PluginRack) -> Option<String> {
    let mut view = std::mem::take(&mut rack.view);
    if view.shown != params.id {
        view = PanelView {
            shown: params.id.clone(),
            ..Default::default()
        };
    }
    ui.label(RichText::new(&params.name).color(theme::ACCENT).strong());
    let found = std::mem::take(&mut rack.found);
    let mut error = None;
    if let Some(running) = rack.get(params.uid) {
        let found = found.iter().find(|f| f.id == params.id);
        let sounds = found.map_or(&[][..], |f| f.sounds.as_slice());
        ui.separator();
        if ui.available_width() >= SIDE_BY_SIDE && !sounds.is_empty() {
            ui.columns(2, |columns| {
                error = self::sounds(&mut columns[0], &mut view, params, running, sounds).err();
                controls(&mut columns[1], &mut view, running);
            });
        } else {
            if !sounds.is_empty() {
                error = self::sounds(ui, &mut view, params, running, sounds).err();
                ui.separator();
            }
            controls(ui, &mut view, running);
        }
    } else if let Some(why) = rack.failure(params.uid) {
        ui.colored_label(theme::RECORD, why);
        ui.label(
            "The channel keeps its notes and settings, and plays again once the plugin is back.",
        );
    } else {
        ui.label("Loading…");
    }
    rack.found = found;
    rack.view = view;
    error
}

fn sounds(
    ui: &mut egui::Ui,
    view: &mut PanelView,
    params: &PluginParams,
    running: &mut Running,
    sounds: &[Sound],
) -> Result<(), String> {
    let current = running.picked().unwrap_or(&params.sound).to_string();
    let shown = matching(sounds, &view.sound_query, view.kind.as_deref());
    let at = place(&shown, view.chosen.as_ref(), &current);
    let mut pick = None;
    heading(ui, format!("SOUNDS · {} of {}", shown.len(), sounds.len()));
    ui.horizontal(|ui| {
        let last = shown.len().saturating_sub(1);
        let back = ui.button("◀").on_hover_text("The sound before in the list");
        if back.clicked() {
            pick = Some(at.map_or(0, |i| i.saturating_sub(1)));
        }
        let next = ui.button("▶").on_hover_text("The next sound in the list");
        if next.clicked() {
            pick = Some(at.map_or(0, |i| (i + 1).min(last)));
        }
        let name = if current.is_empty() {
            "Pick a sound below"
        } else {
            &current
        };
        ui.add(egui::Label::new(RichText::new(name).color(theme::ACCENT)).truncate());
    });
    ui.add(
        egui::TextEdit::singleline(&mut view.sound_query)
            .hint_text("Search sounds, e.g. warm pad")
            .desired_width(f32::INFINITY),
    );
    egui::ComboBox::from_id_salt("plugin-category")
        .selected_text(view.kind.as_deref().unwrap_or("Every kind"))
        .width(ui.available_width() - 8.0)
        .truncate()
        .show_ui(ui, |ui| {
            crate::widgets::pick_value(ui, &mut view.kind, None, "Every kind");
            let mut kinds = distinct(sounds.iter().map(kind));
            kinds.sort_unstable();
            for name in kinds {
                crate::widgets::pick_value(ui, &mut view.kind, Some(name.into()), name);
            }
        });
    let mut list = egui::ScrollArea::vertical()
        .id_salt("plugin-sounds")
        .max_height(LIST_HEIGHT)
        .auto_shrink([false, true]);
    let step = ROW + ui.spacing().item_spacing.y;
    if let Some(index) = pick {
        // Keep the sound stepped to in sight.
        list = list.vertical_scroll_offset((index as f32 * step - LIST_HEIGHT / 2.0).max(0.0));
    }
    list.show_rows(ui, ROW, shown.len(), |ui, rows| {
        for index in rows {
            let sound = shown[index];
            let text = format!("{}  ·  {}", sound.name, sound.category);
            let left = egui::Layout::left_to_right(egui::Align::Center)
                .with_main_justify(true)
                .with_main_align(egui::Align::Min);
            let size = egui::vec2(ui.available_width(), ROW);
            let row = ui.allocate_ui_with_layout(size, left, |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                crate::widgets::pick(ui, at == Some(index), text)
            });
            if row.inner.clicked() {
                pick = Some(index);
            }
        }
    });
    match pick.and_then(|index| shown.get(index)) {
        Some(sound) => {
            view.chosen = Some((*sound).clone());
            running
                .load_sound(sound)
                .map_err(|e| format!("Could not load the sound {e}"))
        }
        None => Ok(()),
    }
}

fn controls(ui: &mut egui::Ui, view: &mut PanelView, running: &mut Running) {
    if running.params.is_empty() {
        return;
    }
    let groups = distinct(running.params.iter().map(|p| p.group.as_str()));
    let title = |group: &str| {
        if group.is_empty() {
            "General".to_string()
        } else {
            group.to_string()
        }
    };
    let mut group = match &view.group {
        Some(group) if groups.contains(&group.as_str()) => group.clone(),
        _ => groups[0].to_string(),
    };
    heading(ui, format!("CONTROLS · {}", running.params.len()));
    egui::ComboBox::from_id_salt("plugin-group")
        .selected_text(title(&group))
        .width(ui.available_width() - 8.0)
        .truncate()
        .show_ui(ui, |ui| {
            for name in groups {
                crate::widgets::pick_value(ui, &mut group, name.to_string(), title(name));
            }
        });
    ui.add(
        egui::TextEdit::singleline(&mut view.control_query)
            .hint_text("Search all controls, e.g. cutoff")
            .desired_width(f32::INFINITY),
    );
    let shown = listed(&running.params, &view.control_query, &group);
    view.group = Some(group);
    if shown.is_empty() {
        ui.label("No controls match.");
    }
    egui::ScrollArea::vertical()
        .id_salt("plugin-controls")
        .max_height(LIST_HEIGHT)
        .auto_shrink([false, true])
        .show_rows(ui, ROW, shown.len(), |ui, rows| {
            for index in rows {
                control(ui, running, shown[index]);
            }
        });
}

/// One control: a slider, its name, and its value in the plugin's words.
fn control(ui: &mut egui::Ui, running: &mut Running, index: usize) {
    let text = running.param_text(index).unwrap_or_default();
    let param = &running.params[index];
    let mut value = param.value;
    let mut slider = egui::Slider::new(&mut value, param.min..=param.max).show_value(false);
    if param.stepped {
        slider = slider.step_by(1.0);
    }
    let tip = format!(
        "{}\n{}: {text}\nDouble-click to reset",
        param.group, param.name
    );
    let (name, reset) = (param.name.clone(), param.default);
    let moved = ui
        .horizontal(|ui| {
            ui.spacing_mut().slider_width = 90.0;
            let slider = ui.add(slider).on_hover_text(tip);
            ui.add(egui::Label::new(format!("{name}  {text}")).truncate());
            (slider.changed(), slider.double_clicked())
        })
        .inner;
    match moved {
        (_, true) => running.set_param(index, reset),
        (true, _) => running.set_param(index, value),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sound(name: &str, category: &str) -> Sound {
        Sound {
            name: name.into(),
            category: category.into(),
            file: None,
            key: None,
        }
    }

    #[test]
    fn sounds_are_found_by_words_in_any_order_from_name_or_folder() {
        let sounds = [
            sound("Warm Strings", "Pads"),
            sound("Warm Sub", "Basses"),
            sound("Cold", "Ann / Pads"),
        ];
        let names = |query: &str, category: Option<&str>| {
            let found = matching(&sounds, query, category);
            found.iter().map(|s| s.name.clone()).collect::<Vec<_>>()
        };
        assert_eq!(names("pad warm", None), ["Warm Strings"]);
        assert_eq!(names("WARM", None).len(), 2);
        assert_eq!(names("", Some("Pads")), ["Warm Strings", "Cold"]);
        assert!(names("brass", None).is_empty());
    }

    #[test]
    fn stepping_past_two_sounds_of_one_name_does_not_go_back() {
        let sounds = [sound("Bell", "A"), sound("Bell", "B"), sound("Bow", "B")];
        let shown = matching(&sounds, "", None);
        assert_eq!(place(&shown, Some(&sounds[1]), "Bell"), Some(1));
        assert_eq!(place(&shown, None, "Bell"), Some(0));
        assert_eq!(place(&shown, Some(&sounds[1]), "Bow"), Some(2));
    }

    #[test]
    fn a_search_reaches_controls_outside_the_part_shown() {
        let param = |name: &str, group: &str| Param {
            id: 1,
            name: name.into(),
            group: group.into(),
            min: 0.0,
            max: 1.0,
            default: 0.0,
            stepped: false,
            value: 0.0,
        };
        let params = [param("Macro 1", "Macros"), param("Cutoff", "Filter")];
        assert_eq!(listed(&params, " ", "Macros"), [0]);
        assert_eq!(listed(&params, "cutoff", "Macros"), [1]);
    }
}
