//! The Write workspace: the patterns and sounds on the left, the channel
//! rack over the piano roll on one time ruler, and the selected channel's
//! settings on the right. The left side is the same in Arrange.

use crate::app::{edit_audio_menu, FaderApp};
use crate::live_control::pattern_place;
use crate::{browser, panels, piano_roll, rack, theme, toolbar, widgets};
use eframe::egui::{
    self, pos2, vec2, Align2, Rect, RichText, ScrollArea, Sense, Stroke, UiBuilder,
};
use fader_core::{MAX_PATTERN_BARS, STEPS_PER_BAR, TICKS_PER_STEP};
use std::sync::atomic::Ordering;

/// Everything left of the first step: a channel's controls in the rack, the
/// tools and the keys in the piano roll.
pub const GUTTER: f32 = 292.0;
const RULER_HEIGHT: f32 = 22.0;
const SPLITTER: f32 = 8.0;
/// The least the piano roll and the rack are squeezed to.
const MIN_PIANO: f32 = 220.0;
const MIN_RACK: f32 = 80.0;
const PATTERN_ROW: f32 = 28.0;

/// Where time runs across the workspace: the same for the ruler, the steps
/// and the notes.
#[derive(Clone, Copy)]
pub struct Timeline {
    /// The part of the screen that shows time.
    pub left: f32,
    pub right: f32,
    pub step_width: f32,
    pub scroll: f32,
    pub bars: u32,
}

impl Timeline {
    pub fn steps(self) -> u32 {
        self.bars * STEPS_PER_BAR
    }

    pub fn x(self, tick: u32) -> f32 {
        self.left - self.scroll + tick as f32 / TICKS_PER_STEP as f32 * self.step_width
    }

    /// The steps at least partly in sight.
    pub fn seen(self) -> std::ops::Range<u32> {
        let first = (self.scroll / self.step_width).floor().max(0.0) as u32;
        let across = ((self.right - self.left) / self.step_width).ceil() as u32 + 1;
        first.min(self.steps())..(first + across).min(self.steps())
    }
}

pub fn show(app: &mut FaderApp, ctx: &egui::Context) {
    side(app, ctx);
    let frame = egui::Frame::none().fill(theme::SURFACE).inner_margin(10.0);
    egui::SidePanel::right("channel")
        .default_width(286.0)
        .width_range(240.0..=460.0)
        .frame(frame)
        .show(ctx, |ui| {
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| panels::channel_panel(app, ui));
        });
    let frame = egui::Frame::none()
        .fill(theme::PANEL)
        .inner_margin(egui::Margin::symmetric(8.0, 6.0));
    egui::CentralPanel::default()
        .frame(frame)
        .show(ctx, |ui| editors(app, ui));
}

/// The patterns, and under them the sounds to add.
pub fn side(app: &mut FaderApp, ctx: &egui::Context) {
    let frame = egui::Frame::none().fill(theme::SURFACE).inner_margin(10.0);
    egui::SidePanel::left("side")
        .default_width(216.0)
        .width_range(170.0..=420.0)
        .frame(frame)
        .show(ctx, |ui| {
            let browser = app.config.browser;
            // The sounds get what the patterns leave, and at least half.
            let list = if browser {
                let rows = app.project.patterns.len() as f32;
                (rows * PATTERN_ROW).min(ui.available_height() * 0.45)
            } else {
                ui.available_height() - 64.0
            };
            patterns(app, ui, list);
            ui.add_space(6.0);
            if widgets::pick(ui, browser, "Sounds")
                .on_hover_text("Samples, instruments and effects to add (F8)")
                .clicked()
            {
                app.config.browser = !browser;
                app.save_config();
            }
            if app.config.browser {
                ui.add_space(4.0);
                browser::panel(app, ui);
            }
        });
}

fn patterns(app: &mut FaderApp, ui: &mut egui::Ui, height: f32) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Patterns").size(theme::LARGE));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("New").on_hover_text("New pattern").clicked() {
                app.view.pattern = app.project.add_pattern();
            }
        });
    });
    let mut delete = None;
    ScrollArea::vertical()
        .id_salt("patterns")
        .max_height(height)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for pattern in 0..app.project.patterns.len() {
                let row = pattern_row(app, ui, pattern);
                if row.clicked() {
                    app.view.pattern = pattern;
                }
                row.context_menu(|ui| {
                    app.view.pattern = pattern;
                    if let Some(channel) = edit_audio_menu(&app.project, ui, pattern) {
                        app.edit_pattern_audio(pattern, channel);
                    }
                    let removable = app.project.patterns.len() > 1;
                    if ui
                        .add_enabled(removable, egui::Button::new("Delete"))
                        .clicked()
                    {
                        delete = Some(pattern);
                        ui.close_menu();
                    }
                });
            }
        });
    if let Some(pattern) = delete {
        app.project.remove_pattern(pattern);
    }
}

fn pattern_row(app: &FaderApp, ui: &mut egui::Ui, index: usize) -> egui::Response {
    let size = vec2(ui.available_width(), PATTERN_ROW);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let Some(pattern) = app.project.patterns.get(index) else {
        return response;
    };
    let chosen = app.view.pattern == index;
    let painter = ui.painter_at(rect);
    if chosen || response.hovered() {
        painter.rect_filled(rect, theme::ROUNDING, theme::RAISED);
    }
    if chosen {
        painter.rect_filled(rect.with_max_x(rect.left() + 2.0), 0.0, theme::ACCENT);
    }
    let mark = Rect::from_center_size(rect.left_center() + vec2(14.0, 0.0), vec2(8.0, 8.0));
    let colour = widgets::palette_colour(pattern_place(app, index));
    painter.rect_filled(mark, 0.0, colour);
    let text = |at, align, text: String, colour| {
        painter.text(at, align, text, theme::font(theme::BODY), colour)
    };
    let length = text(
        rect.right_center() - vec2(6.0, 0.0),
        Align2::RIGHT_CENTER,
        widgets::bars(pattern.bars),
        theme::TEXT_DIM,
    );
    let name = rect.with_max_x(length.left() - 6.0);
    painter.with_clip_rect(name).text(
        rect.left_center() + vec2(26.0, 0.0),
        Align2::LEFT_CENTER,
        &pattern.name,
        theme::font(theme::BODY),
        theme::TEXT,
    );
    response
}

/// The pattern's name, length and swing, and adding channels.
fn pattern_bar(app: &mut FaderApp, ui: &mut egui::Ui) {
    let pattern = app.view.pattern;
    ui.horizontal(|ui| {
        if let Some(p) = app.project.patterns.get_mut(pattern) {
            let name = egui::TextEdit::singleline(&mut p.name)
                .desired_width(150.0)
                .font(theme::font(theme::LARGE));
            ui.add(name).on_hover_text("The pattern's name");
            ui.add(
                egui::DragValue::new(&mut p.bars)
                    .range(1..=MAX_PATTERN_BARS)
                    .custom_formatter(|bars, _| widgets::bars(bars as u32))
                    .custom_parser(|text| text.split_whitespace().next()?.parse().ok()),
            )
            .on_hover_text("The pattern's length");
            ui.add_space(8.0);
            widgets::knob(ui, &mut p.swing, 0.0..=1.0, 0.0, "Swing").on_hover_text(
                "Pushes every second 16th late: about 66% is a triplet shuffle. \
                 Double-click to reset",
            );
            ui.label(format!("Swing {:.0}%", p.swing * 100.0));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.menu_button("Add channel", |ui| toolbar::add_menu(app, ui));
            if app.midi.has_flkey() {
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add_space((ui.available_width() - 210.0).max(0.0));
                    toolbar::pad_modes(app, ui);
                });
            }
        });
    });
}

fn editors(app: &mut FaderApp, ui: &mut egui::Ui) {
    pattern_bar(app, ui);
    ui.add_space(2.0);
    let area = ui.available_rect_before_wrap();
    let bars = app
        .project
        .patterns
        .get(app.view.pattern)
        .map_or(1, |p| p.bars);
    let left = area.left() + GUTTER;
    let step_width = app
        .piano
        .step_width(bars * STEPS_PER_BAR, area.right() - left);
    let furthest = (bars * STEPS_PER_BAR) as f32 * step_width - (area.right() - left);
    let time = Timeline {
        left,
        right: area.right(),
        step_width,
        scroll: app.piano.scroll_x.clamp(0.0, furthest.max(0.0)),
        bars,
    };
    let ruler_area = area.with_max_y(area.top() + RULER_HEIGHT);
    let below = area.with_min_y(ruler_area.bottom());

    // The rack is as tall as its channels, up to about half, or as tall as
    // the line under it was dragged.
    let most = (below.height() - MIN_PIANO - SPLITTER).max(MIN_RACK);
    let wanted = rack::height(app.project.channels.len());
    let height = match app.view.rack_height {
        Some(height) => height.clamp(MIN_RACK, most),
        None => wanted.min(below.height() * 0.52).clamp(MIN_RACK, most),
    };
    let rack_area = below.with_max_y(below.top() + height);
    let splitter = Rect::from_min_size(rack_area.left_bottom(), vec2(area.width(), SPLITTER));
    let piano_area = below.with_min_y(splitter.bottom());

    ruler(app, ui, ruler_area, time);
    ui.allocate_new_ui(UiBuilder::new().max_rect(rack_area), |ui| {
        rack::panel(app, ui, rack_area, time)
    });
    split(app, ui, splitter, height);
    ui.allocate_new_ui(UiBuilder::new().max_rect(piano_area), |ui| {
        piano_roll::panel(app, ui, piano_area, time)
    });

    // Shift and the wheel over the steps move the notes along with them.
    let over = ruler_area.union(rack_area).with_min_x(time.left);
    let sideways = ui.input(|i| {
        let here = i.pointer.hover_pos().is_some_and(|p| over.contains(p));
        if here {
            i.smooth_scroll_delta.x
        } else {
            0.0
        }
    });
    if sideways != 0.0 {
        app.piano.scroll_to((time.scroll - sideways).max(0.0));
    }
}

/// The line between the rack and the piano roll: drag it, or double-click
/// it to fit the rack to its channels again.
fn split(app: &mut FaderApp, ui: &mut egui::Ui, rect: Rect, height: f32) {
    let response = ui.interact(rect, ui.id().with("split"), Sense::click_and_drag());
    let held = response.hovered() || response.dragged();
    if held {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
    }
    if response.dragged() {
        app.view.rack_height = Some(height + response.drag_delta().y);
    }
    if response.double_clicked() {
        app.view.rack_height = None;
    }
    let colour = if held { theme::TEXT_DIM } else { theme::EDGE };
    ui.painter()
        .hline(rect.x_range(), rect.center().y, theme::stroke(1.0, colour));
}

/// Bars and beats over the steps and the notes, with the playhead.
fn ruler(app: &FaderApp, ui: &egui::Ui, rect: Rect, time: Timeline) {
    let painter = ui.painter_at(rect.with_min_x(time.left));
    painter.rect_filled(rect, 0.0, theme::SURFACE);
    let beat = 4.0 * time.step_width;
    for step in time.seen().filter(|step| step % 4 == 0) {
        let x = time.x(step * TICKS_PER_STEP);
        let (bar, beat_in) = (step / STEPS_PER_BAR + 1, step % STEPS_PER_BAR / 4 + 1);
        let first = beat_in == 1;
        let top = if first {
            rect.top()
        } else {
            rect.bottom() - 6.0
        };
        painter.vline(x, top..=rect.bottom(), Stroke::new(1.0_f32, theme::EDGE));
        if !first && beat < 36.0 {
            continue;
        }
        let (text, colour) = if first {
            (bar.to_string(), theme::TEXT)
        } else {
            (format!("{bar}.{beat_in}"), theme::TEXT_DIM)
        };
        painter.text(
            pos2(x + 5.0, rect.center().y),
            Align2::LEFT_CENTER,
            text,
            theme::font(theme::SMALL),
            colour,
        );
    }
    if app.is_playing() && app.view.pattern_mode() {
        let x = time.x(app.shared.tick.load(Ordering::Relaxed));
        let foot = pos2(x, rect.bottom());
        painter.add(egui::Shape::convex_polygon(
            vec![foot + vec2(-5.0, -7.0), foot + vec2(5.0, -7.0), foot],
            theme::PLAYHEAD,
            Stroke::NONE,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_steps_in_sight_are_drawn() {
        let time = Timeline {
            left: 100.0,
            right: 300.0,
            step_width: 20.0,
            scroll: 50.0,
            bars: 2,
        };
        assert_eq!(time.x(0), 50.0);
        assert_eq!(time.seen(), 2..13);
        let end = Timeline {
            scroll: 440.0,
            ..time
        };
        assert_eq!(end.seen(), 22..32);
    }
}
