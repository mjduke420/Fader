//! The Mix workspace: a tall strip for the master and for every insert the
//! song uses, and beside them the selected track with its EQ drawn large
//! and the rest of its effects under it. Inserts nothing plays into fold
//! into one narrow column that adds the next one.

use crate::app::FaderApp;
use crate::mixer_fx::{self, FxKind};
use crate::{gauges, theme, widgets};
use eframe::egui::{
    self, vec2, Align, Button, Layout, Rect, RichText, ScrollArea, Sense, UiBuilder,
};
use fader_core::project::TrackColour;
use fader_core::{AutoTarget, MixTrack, Project, MAX_MIXER_TRACKS};

const STRIP_GAP: f32 = 6.0;
const STRIP_WIDTH: std::ops::RangeInclusive<f32> = 92.0..=150.0;
/// A strip's name, reading, pan, mute and routing; its fader gets the rest.
const STRIP_CHROME: f32 = 134.0;
const MIN_FADER_HEIGHT: f32 = 90.0;
const ADD_WIDTH: f32 = 46.0;
const DETAIL_WIDTH: std::ops::RangeInclusive<f32> = 600.0..=1_300.0;
const DETAIL_GAP: f32 = 14.0;
const CHAIN_WIDTH: f32 = 290.0;
const VOLUME_MAX: f32 = 1.25;

/// The tracks worth a strip: the master, those something plays into, and
/// any that was changed, picked or added by hand.
fn tracks_in_use(project: &Project, picked: usize, added: &[usize]) -> Vec<usize> {
    let colours = project.track_colours();
    let used = |track: usize, mix: &MixTrack| {
        track == 0
            || track == picked
            || added.contains(&track)
            || colours
                .get(track)
                .is_some_and(|c| *c != TrackColour::Unused)
            || project.audio.iter().any(|clip| clip.mixer_track == track)
            || project.voice.mixer_track == track
            || project.guitar.mixer_track == track
            || project.mixer.iter().skip(1).any(|t| t.output == track)
            || !mix.name.starts_with("Insert ")
            || *mix != MixTrack::new(mix.name.clone())
    };
    project
        .mixer
        .iter()
        .enumerate()
        .filter(|(track, mix)| used(*track, mix))
        .map(|(track, _)| track)
        .collect()
}

pub fn show(app: &mut FaderApp, ctx: &egui::Context) {
    let frame = egui::Frame::none().fill(theme::PANEL).inner_margin(10.0);
    egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
        side_chain_banner(app, ui);
        let tracks = tracks_in_use(&app.project, app.view.mixer_selected, &app.view.mixer_added);
        let area = ui.available_rect_before_wrap();
        // The strips take what they need, the selected track the rest; on a
        // wide window the strips grow too.
        let count = tracks.len() as f32;
        let needed = |width: f32| count * (width + STRIP_GAP) + ADD_WIDTH;
        let detail = (area.width() - needed(*STRIP_WIDTH.start()) - DETAIL_GAP)
            .clamp(*DETAIL_WIDTH.start(), *DETAIL_WIDTH.end())
            .min(area.width() * 0.75);
        let room = area.width() - detail - DETAIL_GAP;
        let width = ((room - ADD_WIDTH) / count - STRIP_GAP)
            .clamp(*STRIP_WIDTH.start(), *STRIP_WIDTH.end());
        let strips = area.with_max_x(area.left() + room.min(needed(width)));
        let detail = Rect::from_min_size(
            strips.right_top() + vec2(DETAIL_GAP, 0.0),
            vec2(
                (area.right() - strips.right() - DETAIL_GAP).min(*DETAIL_WIDTH.end()),
                area.height(),
            ),
        );
        ui.allocate_new_ui(UiBuilder::new().max_rect(strips), |ui| {
            ScrollArea::horizontal()
                .id_salt("strips")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = STRIP_GAP;
                        for &track in &tracks {
                            strip(app, ui, track, vec2(width, strips.height()));
                        }
                        add_strip(app, ui, &tracks, strips.height());
                    });
                });
        });
        ui.allocate_new_ui(UiBuilder::new().max_rect(detail), |ui| {
            track_detail(app, ui)
        });
    });
}

/// While choosing where to side chain a channel: what to do, and Escape
/// to give up.
fn side_chain_banner(app: &mut FaderApp, ui: &mut egui::Ui) {
    let Some(from) = app.view.side_chain_from else {
        return;
    };
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        app.view.side_chain_from = None;
        return;
    }
    let name = app.project.mixer.get(from).map_or("", |t| t.name.as_str());
    let text = format!("Click the track to play {name} into. Esc to cancel.");
    ui.label(RichText::new(text).size(theme::LARGE).color(theme::ACCENT));
}

/// Plays one mixer channel into another, so the two are heard together
/// through the second one's effects. Says what happened, or why not.
fn side_chain(project: &mut Project, from: usize, to: usize) -> Result<String, String> {
    let name = |t: usize| {
        project
            .mixer
            .get(t)
            .map_or(String::new(), |m| m.name.clone())
    };
    let (from_name, to_name) = (name(from), name(to));
    if from == 0 {
        return Err("The master plays to the speakers".to_string());
    }
    if from == to {
        return Err(format!("{from_name} cannot play into itself"));
    }
    if !project.route_track(from, to) {
        return Err(format!(
            "{from_name} cannot play into {to_name}: {to_name} already plays into {from_name}"
        ));
    }
    Ok(format!("{from_name} now plays into {to_name}"))
}

/// A track was clicked: it is selected, or takes the one being routed.
fn choose(app: &mut FaderApp, track: usize) {
    match app.view.side_chain_from.take() {
        Some(from) => {
            app.view.status = side_chain(&mut app.project, from, track).unwrap_or_else(|e| e);
        }
        None => app.view.mixer_selected = track,
    }
}

fn strip(app: &mut FaderApp, ui: &mut egui::Ui, track: usize, size: egui::Vec2) {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    // Under everything on it, so that a click beside a control selects it.
    if response.clicked() {
        choose(app, track);
    }
    let selected = app.view.mixer_selected == track;
    let colours = app.project.track_colours();
    let colour = gauges::track_tint(colours.get(track).copied().unwrap_or(TrackColour::Unused));
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, theme::ROUNDING, theme::SURFACE);
    painter.rect_filled(rect.with_max_y(rect.top() + 3.0), 0.0, colour);
    if selected {
        painter.rect_stroke(
            rect.shrink(1.0),
            theme::ROUNDING,
            theme::stroke(2.0, theme::ACCENT),
        );
    }
    let layout = Layout::top_down(Align::Center);
    let inside = UiBuilder::new().max_rect(rect.shrink2(vec2(6.0, 9.0)));
    ui.allocate_new_ui(inside.layout(layout), |ui| {
        controls(app, ui, track, size.y);
    });
}

fn controls(app: &mut FaderApp, ui: &mut egui::Ui, track: usize, height: f32) {
    let peak = app.peaks.get(track).copied().unwrap_or(0.0);
    let Some(settings) = app.project.mixer.get_mut(track) else {
        return;
    };
    let mut automate = None;
    let output = settings.output;
    ui.add(
        egui::Label::new(RichText::new(&settings.name).size(theme::BODY))
            .truncate()
            .selectable(false),
    );
    let fader = vec2(
        ui.available_width(),
        (height - STRIP_CHROME).max(MIN_FADER_HEIGHT),
    );
    let volume = gauges::fader(
        ui,
        &mut settings.volume,
        0.0..=VOLUME_MAX,
        MixTrack::new("").volume,
        peak,
        fader,
    )
    .on_hover_text("Volume: drag, double-click to reset, right-click to automate");
    widgets::automate_menu(&volume, AutoTarget::MixerVolume(track), &mut automate);
    ui.label(RichText::new(db_reading(settings.volume)).color(theme::TEXT_DIM));
    ui.horizontal(|ui| {
        ui.add_space(((ui.available_width() - 56.0) / 2.0).max(0.0));
        let pan = widgets::knob(ui, &mut settings.pan, -1.0..=1.0, 0.0, "Pan");
        widgets::automate_menu(&pan, AutoTarget::MixerPan(track), &mut automate);
        let mute = widgets::pick(ui, settings.mute, "M").on_hover_text("Mute");
        widgets::automate_menu(&mute, AutoTarget::MixerOn(track), &mut automate);
        settings.mute ^= mute.clicked();
    });
    if track != 0 {
        route_button(app, ui, track, output);
    }
    if let Some(target) = automate {
        app.automate(target);
    }
}

/// A fader's volume in dB.
fn db_reading(volume: f32) -> String {
    if volume < 0.001 {
        "off".to_string()
    } else {
        format!("{:+.1} dB", gauges::decibels(volume))
    }
}

/// Where the track plays to. Click it, then the track to play it into (the
/// master to undo). Click it again to give up.
fn route_button(app: &mut FaderApp, ui: &mut egui::Ui, track: usize, output: usize) {
    let picking = app.view.side_chain_from == Some(track);
    let into = match app.project.mixer.get(output) {
        Some(to) if output != 0 => format!("to {}", to.name),
        _ => "to Master".to_string(),
    };
    let text = RichText::new(into).small();
    let button = Button::new(if picking {
        text.color(theme::TEXT_ON)
    } else {
        text
    });
    let button = if picking {
        button.fill(theme::ACCENT)
    } else {
        button
    };
    let hint = "Where this track plays to. Click, then click the track to play it into (side chain); the master puts it back";
    if ui.add(button.truncate()).on_hover_text(hint).clicked() {
        app.view.side_chain_from = if picking { None } else { Some(track) };
    }
}

/// The inserts not in use, as one narrow column that brings out the next.
fn add_strip(app: &mut FaderApp, ui: &mut egui::Ui, shown: &[usize], height: f32) {
    let (rect, response) = ui.allocate_exact_size(vec2(ADD_WIDTH, height), Sense::click());
    let free = MAX_MIXER_TRACKS - shown.len();
    let fill = if response.hovered() {
        theme::RAISED
    } else {
        theme::SURFACE
    };
    ui.painter().rect_filled(rect, theme::ROUNDING, fill);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "+",
        theme::font(theme::TITLE),
        theme::TEXT_DIM,
    );
    let hint = format!("Add a mixer track ({free} free)");
    if response.on_hover_text(hint).clicked() {
        let unused = (1..app.project.mixer.len()).find(|track| !shown.contains(track));
        match unused.or_else(|| app.project.add_mixer_track()) {
            Some(track) => {
                app.view.mixer_added.push(track);
                app.view.mixer_selected = track;
            }
            None => app.view.status = "The mixer is full.".to_string(),
        }
    }
}

/// The selected track: its name and routing, its EQ, and its other effects.
fn track_detail(app: &mut FaderApp, ui: &mut egui::Ui) {
    let track = app.view.mixer_selected;
    ui.horizontal(|ui| {
        if let Some(settings) = app.project.mixer.get_mut(track) {
            let name = egui::TextEdit::singleline(&mut settings.name)
                .font(theme::font(theme::LARGE))
                .desired_width(180.0);
            ui.add(name).on_hover_text("The track's name");
        }
        output_picker(app, ui);
        ui.label(RichText::new(routing(&app.project, track)).color(theme::TEXT_DIM));
    });
    ui.add_space(6.0);
    let height = (ui.available_height() * 0.5).clamp(220.0, 560.0);
    ui.allocate_ui(vec2(ui.available_width(), height), |ui| {
        mixer_fx::editor(app, ui, FxKind::Eq);
    });
    ui.add_space(8.0);
    ui.separator();
    ui.add_space(4.0);
    ui.horizontal_top(|ui| {
        let column = Layout::top_down(Align::Min);
        let height = ui.available_height();
        ui.allocate_ui_with_layout(vec2(CHAIN_WIDTH, height), column, |ui| {
            ui.set_width(CHAIN_WIDTH);
            ScrollArea::vertical()
                .id_salt("effects")
                .auto_shrink([false, false])
                .show(ui, |ui| mixer_fx::list(app, ui));
        });
        ui.add_space(18.0);
        let width = ui.available_width().min(460.0);
        ui.allocate_ui_with_layout(vec2(width, height), column, |ui| {
            ui.set_width(width);
            ui.spacing_mut().slider_width = (width - 190.0).max(100.0);
            ScrollArea::vertical()
                .id_salt("effect")
                .auto_shrink([false, false])
                .show(ui, |ui| mixer_fx::editor(app, ui, app.view.fx));
        });
    });
}

/// Where a track's sound goes: the master or another insert.
fn output_picker(app: &mut FaderApp, ui: &mut egui::Ui) {
    let track = app.view.mixer_selected;
    let Some(current) = app.project.mixer.get(track).map(|t| t.output) else {
        return;
    };
    if track == 0 {
        return;
    }
    let name = |index: usize| {
        app.project
            .mixer
            .get(index)
            .map_or("Master", |t| t.name.as_str())
    };
    let mut chosen = current;
    ui.label(RichText::new("plays into").color(theme::TEXT_DIM));
    egui::ComboBox::from_id_salt("mixer_output")
        .selected_text(name(current))
        .width(120.0)
        .show_ui(ui, |ui| {
            for target in 0..app.project.mixer.len() {
                if app.project.can_route(track, target) {
                    widgets::pick_value(ui, &mut chosen, target, name(target));
                }
            }
        })
        .response
        .on_hover_text("Play this track into another one to share its effects");
    if chosen != current {
        app.project.route_track(track, chosen);
    }
}

/// What else the track is tied to, in words.
fn routing(project: &Project, track: usize) -> String {
    let mut said = Vec::new();
    let into: Vec<&str> = project
        .mixer
        .iter()
        .enumerate()
        .skip(1)
        .filter(|(from, t)| track != 0 && t.output == track && *from != track)
        .map(|(_, t)| t.name.as_str())
        .collect();
    if !into.is_empty() {
        let verb = if into.len() == 1 { "plays" } else { "play" };
        said.push(format!("{} {verb} into it", into.join(" and ")));
    }
    if let Some(duck) = project.mixer.get(track).map(|t| &t.fx.duck) {
        if duck.on {
            let source = duck.source.and_then(|c| project.channels.get(c));
            said.push(match source {
                Some(channel) => format!("dips when {} plays", channel.name),
                None => "dips on every beat".to_string(),
            });
        }
    }
    said.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use fader_core::Channel;

    fn project() -> Project {
        let mut p = Project::new();
        p.mixer[1].name = "Drums".into();
        p.mixer[2].name = "Bus".into();
        p
    }

    #[test]
    fn side_chaining_plays_one_channel_into_another() {
        let mut p = project();
        let said = side_chain(&mut p, 1, 2).unwrap();
        assert_eq!(p.mixer[1].output, 2);
        assert_eq!(said, "Drums now plays into Bus");
        assert_eq!(routing(&p, 2), "Drums plays into it");
        assert_eq!(routing(&p, 1), "");
    }

    #[test]
    fn side_chaining_refuses_loops_itself_and_the_master() {
        let mut p = project();
        side_chain(&mut p, 1, 2).unwrap();
        assert!(side_chain(&mut p, 2, 1).is_err(), "would loop back");
        assert_eq!(p.mixer[2].output, 0, "left as it was");
        assert!(side_chain(&mut p, 1, 1).is_err(), "into itself");
        assert!(
            side_chain(&mut p, 0, 2).is_err(),
            "the master plays to the speakers"
        );
    }

    #[test]
    fn only_tracks_in_use_get_a_strip() {
        let mut p = Project::new();
        assert_eq!(tracks_in_use(&p, 0, &[]), [0]);
        p.add_channel(Channel::synth("Lead"));
        p.channels[0].mixer_track = 3;
        p.mixer[5].fx.delay.on = true;
        p.mixer[6].name = "Bus".into();
        assert_eq!(tracks_in_use(&p, 0, &[]), [0, 3, 5, 6]);
        assert_eq!(tracks_in_use(&p, 1, &[2]), [0, 1, 2, 3, 5, 6]);
        p.mixer[3].output = 7;
        assert!(tracks_in_use(&p, 0, &[]).contains(&7), "played into");
    }

    #[test]
    fn volumes_read_in_decibels() {
        assert_eq!(db_reading(1.0), "+0.0 dB");
        assert_eq!(db_reading(0.5), "-6.0 dB");
        assert_eq!(db_reading(0.0), "off");
    }
}
