//! The lit controls: an LED-ladder fader whose segments also show the
//! level, a ring knob that fills with colour, and colour fades and glows for
//! pads.

use crate::{theme, widgets};
use eframe::egui::{
    self, epaint::Shadow, pos2, vec2, Color32, Mesh, Pos2, Rect, Response, Sense, Shape, Stroke, Ui,
};
use std::f32::consts::{FRAC_PI_2, TAU};
use std::ops::RangeInclusive;

/// Segment height and the gap between segments, in points.
const SEGMENT: f32 = 5.0;
const SEGMENT_GAP: f32 = 3.0;
/// The top segments light yellow, the very top red, as on a level meter.
const HOT_SEGMENTS: usize = 4;
const PEAK_SEGMENTS: usize = 2;
const HOT: Color32 = Color32::from_rgb(0xff, 0xd2, 0x3f);
const PEAK: Color32 = Color32::from_rgb(0xff, 0x5e, 0x3a);
const DARK: Color32 = Color32::from_rgb(0x1b, 0x1d, 0x22);
/// How much colour a segment below the fader keeps while no sound reaches it.
const LIT_SHADE: f32 = 0.3;
const NOTCH_HEIGHT: f32 = 10.0;
/// The ring knob sweeps 270 degrees, from bottom left to bottom right.
const KNOB_SWEEP: f32 = TAU * 0.75;
const KNOB_TRAVEL: f32 = 160.0;
const CORNER_STEPS: usize = 6;

/// How one segment of a ladder is lit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Segment {
    Dark,
    /// Below the fader with no sound reaching it, or sound above the fader.
    Lit,
    /// Sound reaching it, below the fader.
    On,
    /// Sound in the top segments: yellow, and red at the very top.
    Hot,
    Peak,
}

/// How each of `count` segments is lit (bottom first) for a fader at
/// `position` and a level at `level`, both 0 to 1 of the ladder's height.
/// The level shows through the whole ladder, as a meter, in the channel's
/// full colour only below the fader.
pub fn segments(count: usize, position: f32, level: f32) -> Vec<Segment> {
    let up_to = |share: f32| (share.clamp(0.0, 1.0) * count as f32).round() as usize;
    let (fader, sound) = (up_to(position), up_to(level));
    (0..count)
        .map(|k| match (k < sound, k < fader) {
            (true, _) if k + PEAK_SEGMENTS >= count => Segment::Peak,
            (true, _) if k + HOT_SEGMENTS >= count => Segment::Hot,
            (true, true) => Segment::On,
            (true, false) | (false, true) => Segment::Lit,
            (false, false) => Segment::Dark,
        })
        .collect()
}

/// A fader drawn as a column of LEDs in `colour`: they light up to the
/// fader and flicker with `level` (linear, on the same scale as `value`).
/// Drag to move, double-click to put it back at `default`; `unity` gets a
/// faint mark at the side.
#[allow(clippy::too_many_arguments)]
pub fn ladder_fader(
    ui: &mut Ui,
    value: &mut f32,
    range: RangeInclusive<f32>,
    default: f32,
    unity: f32,
    level: f32,
    colour: Color32,
    size: egui::Vec2,
) -> Response {
    let (area, mut response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    // The notch stays inside the fader at both ends of its travel.
    let rect = area.shrink2(vec2(0.0, NOTCH_HEIGHT / 2.0));
    if response.dragged() {
        *value = widgets::fader_drag(*value, response.drag_delta().y, &range, rect.height());
        response.mark_changed();
    }
    if response.double_clicked() {
        *value = default;
        response.mark_changed();
    }
    let (lo, hi) = (*range.start(), *range.end());
    let share = |v: f32| ((v - lo) / (hi - lo)).clamp(0.0, 1.0);
    let count = (((rect.height() + SEGMENT_GAP) / (SEGMENT + SEGMENT_GAP)) as usize).max(4);
    let column = rect.shrink2(vec2(rect.width() * 0.18, 0.0));
    let painter = ui.painter();
    for (k, lit) in segments(count, share(*value), share(level))
        .into_iter()
        .enumerate()
    {
        let bottom = rect.bottom() - k as f32 * (SEGMENT + SEGMENT_GAP);
        let segment = Rect::from_min_max(
            pos2(column.left(), bottom - SEGMENT),
            pos2(column.right(), bottom),
        );
        let fill = match lit {
            Segment::Dark => DARK,
            Segment::Lit => blend(colour, DARK, LIT_SHADE),
            Segment::On => colour,
            Segment::Hot => HOT,
            Segment::Peak => PEAK,
        };
        if matches!(lit, Segment::On | Segment::Hot | Segment::Peak) {
            glow(painter, segment, 2.0, fill, 6.0);
        }
        painter.rect_filled(segment, 1.5, fill);
    }
    let unity_y = rect.bottom() - share(unity) * rect.height();
    painter.hline(
        rect.left()..=rect.left() + 3.0,
        unity_y,
        theme::stroke(2.0, theme::TEXT_DIM),
    );
    let notch_y = rect.bottom() - share(*value) * rect.height();
    let notch = Rect::from_center_size(
        pos2(rect.center().x, notch_y),
        vec2(rect.width(), NOTCH_HEIGHT),
    );
    let white = if response.dragged() || response.hovered() {
        Color32::WHITE
    } else {
        Color32::from_gray(225)
    };
    glow(painter, notch, NOTCH_HEIGHT / 2.0, Color32::WHITE, 8.0);
    painter.rect_stroke(notch, NOTCH_HEIGHT / 2.0, Stroke::new(2.0_f32, white));
    response
}

/// A knob drawn as a ring that fills with `colour` from the start of its
/// travel, or from the middle when `centred` (for a control whose middle is
/// off). Drag up and down to turn, double-click for `default`.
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
    let share = ((*value - lo) / (hi - lo)).clamp(0.0, 1.0);
    let centre = rect.center();
    let radius = diameter / 2.0 - 3.0;
    let width = (diameter * 0.12).max(3.0);
    let painter = ui.painter();
    // Angles run clockwise from the bottom left, 0 to 1 of the sweep.
    let start = FRAC_PI_2 + (TAU - KNOB_SWEEP) / 2.0;
    let at = |t: f32| start + t * KNOB_SWEEP;
    arc(
        painter,
        centre,
        radius,
        at(0.0),
        at(1.0),
        Stroke::new(width, DARK),
    );
    let (from, to) = if centred {
        (share.min(0.5), share.max(0.5))
    } else {
        (0.0, share)
    };
    if to - from > 0.005 {
        arc(
            painter,
            centre,
            radius,
            at(from),
            at(to),
            Stroke::new(width, colour),
        );
    }
    let face = radius - width;
    painter.circle_filled(centre, face, Color32::from_rgb(0x17, 0x19, 0x1e));
    let pointer = vec2(at(share).cos(), at(share).sin());
    painter.line_segment(
        [
            centre + pointer * face * 0.35,
            centre + pointer * (face - 1.0),
        ],
        Stroke::new(2.0_f32, Color32::WHITE),
    );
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

/// A soft coloured glow behind `rect`.
pub fn glow(painter: &egui::Painter, rect: Rect, rounding: f32, colour: Color32, blur: f32) {
    let shadow = Shadow {
        offset: egui::Vec2::ZERO,
        blur,
        spread: 0.0,
        color: colour.gamma_multiply(0.55),
    };
    painter.add(shadow.as_shape(rect, rounding));
}

/// A rounded rectangle that fades from `top` to `bottom`.
pub fn fade_rect(painter: &egui::Painter, rect: Rect, radius: f32, top: Color32, bottom: Color32) {
    let radius = radius.min(rect.width() / 2.0).min(rect.height() / 2.0);
    let colour_at = |y: f32| {
        let t = ((y - rect.top()) / rect.height()).clamp(0.0, 1.0);
        blend(bottom, top, t)
    };
    let corners = [
        (pos2(rect.right() - radius, rect.top() + radius), -FRAC_PI_2),
        (pos2(rect.right() - radius, rect.bottom() - radius), 0.0),
        (
            pos2(rect.left() + radius, rect.bottom() - radius),
            FRAC_PI_2,
        ),
        (
            pos2(rect.left() + radius, rect.top() + radius),
            std::f32::consts::PI,
        ),
    ];
    let mut mesh = Mesh::default();
    mesh.colored_vertex(rect.center(), colour_at(rect.center().y));
    for (centre, start) in corners {
        for step in 0..=CORNER_STEPS {
            let angle = start + FRAC_PI_2 * step as f32 / CORNER_STEPS as f32;
            let point = centre + vec2(angle.cos(), angle.sin()) * radius;
            mesh.colored_vertex(point, colour_at(point.y));
        }
    }
    let rim = mesh.vertices.len() as u32 - 1;
    for i in 1..=rim {
        mesh.add_triangle(0, i, if i == rim { 1 } else { i + 1 });
    }
    painter.add(Shape::mesh(mesh));
}

/// A bar that fades from `left` through `middle` to `right`.
pub fn fade_across(
    painter: &egui::Painter,
    rect: Rect,
    left: Color32,
    middle: Color32,
    right: Color32,
) {
    let mut mesh = Mesh::default();
    let xs = [rect.left(), rect.center().x, rect.right()];
    for (x, colour) in xs.into_iter().zip([left, middle, right]) {
        mesh.colored_vertex(pos2(x, rect.top()), colour);
        mesh.colored_vertex(pos2(x, rect.bottom()), colour);
    }
    for quad in 0..2u32 {
        let k = quad * 2;
        mesh.add_triangle(k, k + 1, k + 2);
        mesh.add_triangle(k + 1, k + 3, k + 2);
    }
    painter.add(Shape::mesh(mesh));
}

/// Unused controls are grey; in use, they take the colour of what plays
/// through them, or white when several colours meet.
pub const UNUSED: Color32 = Color32::from_rgb(0x8a, 0x8f, 0x99);
pub const MIXED: Color32 = Color32::from_rgb(0xe8, 0xea, 0xf0);

/// The colour of a mixer track, from the channels reaching it.
pub fn track_tint(colour: fader_core::project::TrackColour) -> Color32 {
    use fader_core::project::TrackColour;
    match colour {
        TrackColour::Unused => UNUSED,
        TrackColour::One(place) => widgets::palette_colour(place),
        TrackColour::Mixed => MIXED,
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
    use Segment::*;

    #[test]
    fn segments_light_to_the_fader_and_the_sound_shows_on_top() {
        let lit = segments(10, 0.5, 0.0);
        assert_eq!(&lit[..5], &[Lit; 5]);
        assert_eq!(&lit[5..], &[Dark; 5]);
        let playing = segments(10, 0.5, 0.3);
        assert_eq!(&playing[..3], &[On; 3]);
        assert_eq!(&playing[3..5], &[Lit; 2]);
    }

    #[test]
    fn loud_sound_turns_the_top_yellow_then_red_even_above_the_fader() {
        let loud = segments(10, 0.5, 1.0);
        assert_eq!(&loud[..5], &[On; 5]);
        assert_eq!(loud[5], Lit, "sound above the fader, not yet hot");
        assert_eq!(&loud[6..8], &[Hot; 2]);
        assert_eq!(&loud[8..], &[Peak; 2]);
    }

    #[test]
    fn out_of_range_inputs_stay_within_the_ladder() {
        assert_eq!(segments(6, 2.0, -1.0), vec![Lit; 6]);
        assert_eq!(segments(6, -1.0, 0.0), vec![Dark; 6]);
    }

    #[test]
    fn blending_goes_from_one_colour_to_the_other() {
        let (red, black) = (Color32::from_rgb(200, 0, 0), Color32::BLACK);
        assert_eq!(blend(red, black, 1.0), red);
        assert_eq!(blend(red, black, 0.0), black);
        assert_eq!(blend(red, black, 0.5), Color32::from_rgb(100, 0, 0));
    }
}
