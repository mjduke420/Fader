//! The controls drawn by hand: the one knob used everywhere, the mixer's
//! fader with its level beside it, level bars and waveforms.

use crate::{theme, widgets};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, Pos2, Rect, Response, Sense, Shape, Stroke, Ui,
};
use std::f32::consts::{FRAC_PI_2, TAU};
use std::ops::RangeInclusive;

/// A knob sweeps 270 degrees, from bottom left to bottom right.
const KNOB_SWEEP: f32 = TAU * 0.75;
const KNOB_TRAVEL: f32 = 160.0;
const CAP: egui::Vec2 = vec2(26.0, 14.0);
/// The levels marked beside a fader, in dB.
const FADER_MARKS: [f32; 6] = [0.0, -3.0, -6.0, -12.0, -20.0, -40.0];
/// Marks closer together than this lose their number.
const MARK_GAP: f32 = 13.0;
/// The bottom of every level bar, in dB.
const LEVEL_FLOOR: f32 = -60.0;
const TOO_LOUD: f32 = 0.98;

/// How a knob is drawn, wherever it is.
pub struct KnobLook {
    /// 0 to 1 of its travel, or none when nobody knows where it stands.
    pub share: Option<f32>,
    /// Fills from the middle, for a control whose middle is off.
    pub centred: bool,
    pub colour: Color32,
    pub hovered: bool,
}

/// Where a knob at `share` of its travel points: clockwise from bottom left.
pub fn knob_angle(share: f32) -> f32 {
    FRAC_PI_2 + (TAU - KNOB_SWEEP) / 2.0 + share.clamp(0.0, 1.0) * KNOB_SWEEP
}

/// The knob: a ring that fills up, and a line that points.
pub fn paint_knob(painter: &egui::Painter, centre: Pos2, radius: f32, look: &KnobLook) {
    let width = (radius * 0.16).clamp(2.0, 6.0);
    let ring = radius - width / 2.0;
    let line = |from: f32, to: f32, colour: Color32| {
        let (from, to) = (knob_angle(from), knob_angle(to));
        arc(painter, centre, ring, from, to, Stroke::new(width, colour));
    };
    line(0.0, 1.0, theme::EDGE);
    let face = radius - width - 1.0;
    let fill = if look.hovered {
        theme::EDGE
    } else {
        theme::RAISED
    };
    painter.circle_filled(centre, face, fill);
    let Some(share) = look.share.map(|s| s.clamp(0.0, 1.0)) else {
        return;
    };
    let (from, to) = if look.centred {
        (share.min(0.5), share.max(0.5))
    } else {
        (0.0, share)
    };
    if to - from > 0.005 {
        line(from, to, look.colour);
    }
    let angle = knob_angle(share);
    let way = vec2(angle.cos(), angle.sin());
    painter.line_segment(
        [centre + way * face * 0.3, centre + way * face * 0.92],
        Stroke::new((radius * 0.1).clamp(1.5, 3.5), theme::TEXT),
    );
}

/// A knob to turn: drag up and down, double-click for `default`.
pub fn ring_knob(
    ui: &mut Ui,
    value: &mut f32,
    range: RangeInclusive<f32>,
    default: f32,
    centred: bool,
    colour: Color32,
    diameter: f32,
) -> Response {
    let (rect, mut response) =
        ui.allocate_exact_size(vec2(diameter, diameter), Sense::click_and_drag());
    let (lo, hi) = (*range.start(), *range.end());
    if response.dragged() {
        *value = (*value - response.drag_delta().y * (hi - lo) / KNOB_TRAVEL).clamp(lo, hi);
        response.mark_changed();
    }
    if response.double_clicked() {
        *value = default;
        response.mark_changed();
    }
    let look = KnobLook {
        share: Some((*value - lo) / (hi - lo)),
        centred,
        colour,
        hovered: response.hovered() || response.dragged(),
    };
    paint_knob(ui.painter(), rect.center(), diameter / 2.0, &look);
    response
}

fn arc(painter: &egui::Painter, centre: Pos2, radius: f32, from: f32, to: f32, stroke: Stroke) {
    let steps = (((to - from).abs() / TAU) * 64.0).ceil().max(2.0) as usize;
    let points = (0..=steps)
        .map(|i| {
            let angle = from + (to - from) * i as f32 / steps as f32;
            centre + vec2(angle.cos(), angle.sin()) * radius
        })
        .collect();
    painter.add(Shape::line(points, stroke));
}

/// How far up a level bar a level reaches, 0 to 1 over 60 dB, so that
/// quiet sound still shows.
pub fn level_share(level: f32) -> f32 {
    ((decibels(level) - LEVEL_FLOOR) / -LEVEL_FLOOR).clamp(0.0, 1.0)
}

pub fn decibels(level: f32) -> f32 {
    20.0 * level.max(1e-6).log10()
}

pub fn level_colour(level: f32) -> Color32 {
    if level >= TOO_LOUD {
        theme::RECORD
    } else {
        theme::SIGNAL
    }
}

/// A level bar lying down, filling from the left.
pub fn level_bar(ui: &mut Ui, level: f32, size: egui::Vec2) -> Rect {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(rect, theme::ROUNDING, theme::WELL);
    let mut lit = rect;
    lit.set_width(rect.width() * level_share(level));
    ui.painter()
        .rect_filled(lit, theme::ROUNDING, level_colour(level));
    rect
}

/// A mixer fader with a dB scale on its left and the level on its right.
/// Drag to move, double-click to put it back at `default`.
pub fn fader(
    ui: &mut Ui,
    value: &mut f32,
    range: RangeInclusive<f32>,
    default: f32,
    level: f32,
    size: egui::Vec2,
) -> Response {
    let (area, mut response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    // The cap stays inside the fader at both ends of its travel.
    let rect = area.shrink2(vec2(0.0, CAP.y / 2.0));
    if response.dragged() {
        *value = widgets::fader_drag(*value, response.drag_delta().y, &range, rect.height());
        response.mark_changed();
    }
    if response.double_clicked() {
        *value = default;
        response.mark_changed();
    }
    let (lo, hi) = (*range.start(), *range.end());
    let y_of = |v: f32| rect.bottom() - ((v - lo) / (hi - lo)).clamp(0.0, 1.0) * rect.height();
    let painter = ui.painter_at(area);
    let groove = rect.center().x + 4.0;
    let mut last = f32::NEG_INFINITY;
    for db in FADER_MARKS {
        let y = y_of(10f32.powf(db / 20.0));
        let mark = theme::stroke(1.0, theme::EDGE);
        painter.hline(groove - 14.0..=groove - 8.0, y, mark);
        if y - last < MARK_GAP {
            continue;
        }
        last = y;
        painter.text(
            pos2(groove - 18.0, y),
            Align2::RIGHT_CENTER,
            format!("{db:.0}"),
            theme::font(theme::SMALL),
            theme::TEXT_DIM,
        );
    }
    let slot = Rect::from_center_size(pos2(groove, rect.center().y), vec2(4.0, rect.height()));
    painter.rect_filled(slot, theme::ROUNDING, theme::WELL);
    let meter = Rect::from_min_max(
        pos2(groove + 18.0, rect.top()),
        pos2(groove + 26.0, rect.bottom()),
    );
    painter.rect_filled(meter, theme::ROUNDING, theme::WELL);
    let lit = meter.with_min_y(meter.bottom() - meter.height() * level_share(level));
    painter.rect_filled(lit, theme::ROUNDING, level_colour(level));
    let cap = Rect::from_center_size(pos2(groove, y_of(*value)), CAP);
    let rim = if response.hovered() || response.dragged() {
        theme::TEXT
    } else {
        theme::TEXT_DIM
    };
    painter.rect(cap, theme::ROUNDING, theme::RAISED, theme::stroke(1.0, rim));
    painter.hline(
        cap.shrink(4.0).x_range(),
        cap.center().y,
        theme::stroke(1.5, theme::TEXT),
    );
    response
}

/// A waveform across `rect`, a line for each of `peaks`, coloured by
/// `colour` from how far along it is, 0 to 1.
pub fn wave(
    painter: &egui::Painter,
    rect: Rect,
    peaks: &[f32],
    loudest: f32,
    colour: impl Fn(f32) -> Color32,
) {
    let step = rect.width() / peaks.len().max(1) as f32;
    // Overlapping a little, so no gaps show between columns.
    let width = step.max(1.0) + 0.5;
    for (column, &peak) in peaks.iter().enumerate() {
        let along = (column as f32 + 0.5) / peaks.len() as f32;
        let x = rect.left() + along * rect.width();
        let half = ((peak / loudest.max(1e-4)).min(1.0) * rect.height() / 2.0).max(0.5);
        let line = (rect.center().y - half)..=(rect.center().y + half);
        painter.vline(x, line, theme::stroke(width, colour(along)));
    }
}

/// The loudest of `peaks`, to draw a waveform as tall as fits.
pub fn loudest(peaks: &[f32]) -> f32 {
    peaks.iter().fold(1e-4f32, |m, &p| m.max(p))
}

/// The colour of a mixer track, from the channels reaching it: grey with
/// none, white when several colours meet.
pub fn track_tint(colour: fader_core::project::TrackColour) -> Color32 {
    use fader_core::project::TrackColour;
    match colour {
        TrackColour::Unused => theme::LED_OFF,
        TrackColour::One(place) => widgets::palette_colour(place),
        TrackColour::Mixed => theme::LED_ON,
    }
}

/// `a` mixed with `b`: all `a` at 1, all `b` at 0.
pub fn blend(a: Color32, b: Color32, amount: f32) -> Color32 {
    let t = amount.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| (f32::from(x) * t + f32::from(y) * (1.0 - t)).round() as u8;
    Color32::from_rgb(mix(a.r(), b.r()), mix(a.g(), b.g()), mix(a.b(), b.b()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_knob_points_down_left_at_rest_and_up_in_the_middle() {
        let way = |share: f32| (knob_angle(share).cos(), knob_angle(share).sin());
        assert!(way(0.0).0 < 0.0 && way(0.0).1 > 0.0);
        assert!(way(0.5).0.abs() < 1e-3 && way(0.5).1 < 0.0);
        assert!(way(1.0).0 > 0.0 && way(1.0).1 > 0.0);
        assert_eq!(knob_angle(2.0), knob_angle(1.0), "it stops at the end");
    }

    #[test]
    fn a_level_bar_shows_quiet_sound_and_stops_at_both_ends() {
        assert_eq!(level_share(0.0), 0.0);
        assert_eq!(level_share(1.0), 1.0);
        assert_eq!(level_share(4.0), 1.0);
        assert!((level_share(0.0316) - 0.5).abs() < 0.01, "-30 dB is half");
        assert_eq!(level_colour(1.0), theme::RECORD);
        assert_eq!(level_colour(0.5), theme::SIGNAL);
    }

    #[test]
    fn blending_goes_from_one_colour_to_the_other() {
        let (red, black) = (Color32::from_rgb(200, 0, 0), Color32::BLACK);
        assert_eq!(blend(red, black, 1.0), red);
        assert_eq!(blend(red, black, 0.0), black);
        assert_eq!(blend(red, black, 0.5), Color32::from_rgb(100, 0, 0));
    }
}
