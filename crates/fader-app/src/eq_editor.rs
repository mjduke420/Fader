//! The parametric EQ's editor: a curve with one coloured handle per band.
//! Drag a handle sideways for frequency and up or down for boost or cut,
//! scroll over the graph to widen or narrow the chosen band, double-click a
//! handle to flatten it. The row below sets the chosen band exactly.

use crate::mixer_fx::Automate;
use crate::{theme, widgets};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Pos2, Rect, Sense};
use fader_core::{
    EqFx, EqShape, FxParam, EQ_BANDS, EQ_MAX_FREQ, EQ_MAX_GAIN, EQ_MAX_Q, EQ_MIN_FREQ, EQ_MIN_Q,
};
use fader_engine::eq_response_db;

/// Graphs at least this wide get the finer frequency and dB marks.
const ROOMY: f32 = 400.0;
const HANDLE_RADIUS: f32 = 6.0;
/// How close the pointer must be to a handle to take it.
const REACH: f32 = 16.0;
/// Pixels between the points the curve is drawn through.
const CURVE_SPACING: f32 = 3.0;
/// The curve looks the same at any usual sample rate; this one draws it.
const DRAW_RATE: f32 = 48_000.0;
const MARKS: [(f32, &str); 3] = [(100.0, "100"), (1_000.0, "1k"), (10_000.0, "10k")];
const FINE_MARKS: [(f32, &str); 9] = [
    (50.0, "50"),
    (100.0, "100"),
    (200.0, "200"),
    (500.0, "500"),
    (1_000.0, "1k"),
    (2_000.0, "2k"),
    (5_000.0, "5k"),
    (10_000.0, "10k"),
    (15_000.0, "15k"),
];
const GAIN_MARKS: [f32; 4] = [-12.0, -6.0, 6.0, 12.0];
/// Places in the channel palette, one per band: red, orange, green, cyan, purple.
const BAND_COLOURS: [usize; EQ_BANDS] = [0, 1, 3, 4, 6];
/// How fast scrolling changes a band's width.
const SCROLL_RATE: f32 = 0.004;

fn band_colour(band: usize) -> Color32 {
    widgets::palette_colour(BAND_COLOURS[band % EQ_BANDS])
}

fn freq_x(rect: Rect, freq: f32) -> f32 {
    let along = (freq / EQ_MIN_FREQ).ln() / (EQ_MAX_FREQ / EQ_MIN_FREQ).ln();
    rect.left() + along * rect.width()
}

fn x_freq(rect: Rect, x: f32) -> f32 {
    let along = ((x - rect.left()) / rect.width()).clamp(0.0, 1.0);
    EQ_MIN_FREQ * (EQ_MAX_FREQ / EQ_MIN_FREQ).powf(along)
}

fn gain_y(rect: Rect, gain: f32) -> f32 {
    rect.center().y - gain / EQ_MAX_GAIN * rect.height() / 2.0
}

fn y_gain(rect: Rect, y: f32) -> f32 {
    ((rect.center().y - y) / (rect.height() / 2.0) * EQ_MAX_GAIN).clamp(-EQ_MAX_GAIN, EQ_MAX_GAIN)
}

fn handle_pos(rect: Rect, eq: &EqFx, band: usize) -> Pos2 {
    pos2(
        freq_x(rect, eq.bands[band].freq),
        gain_y(rect, eq.bands[band].gain),
    )
}

/// The band whose handle is nearest a point, if one is within reach.
fn nearest(rect: Rect, eq: &EqFx, at: Pos2) -> Option<usize> {
    (0..EQ_BANDS)
        .map(|band| (band, handle_pos(rect, eq, band).distance(at)))
        .filter(|(_, distance)| *distance <= REACH)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(band, _)| band)
}

pub fn show(ui: &mut egui::Ui, eq: &mut EqFx, size: egui::Vec2, auto: &mut Automate) {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let chosen_id = response.id.with("band");
    let held_id = response.id.with("held");
    let mut chosen: usize = ui.data(|d| d.get_temp(chosen_id)).unwrap_or(0) % EQ_BANDS;
    let mut held: bool = ui.data(|d| d.get_temp(held_id)).unwrap_or(false);
    let pointer = response.interact_pointer_pos();

    // Where the pointer took hold of a handle, measured from the handle's middle.
    let grab_id = response.id.with("grab");
    let mut grab: egui::Vec2 = ui.data(|d| d.get_temp(grab_id)).unwrap_or_default();
    if response.drag_started() || response.clicked() {
        let press = ui.input(|i| i.pointer.press_origin()).or(pointer);
        let hit = press.and_then(|at| nearest(rect, eq, at));
        held = response.drag_started() && hit.is_some();
        if let (Some(band), Some(at)) = (hit, press) {
            chosen = band;
            grab = at - handle_pos(rect, eq, band);
        }
    }
    if !response.dragged() && !response.drag_started() {
        held = false;
    }
    if let (true, Some(at)) = (held && response.dragged(), pointer) {
        eq.bands[chosen].freq = x_freq(rect, at.x - grab.x);
        eq.bands[chosen].gain = y_gain(rect, at.y - grab.y);
    }
    if response.double_clicked() {
        if let Some(band) = pointer.and_then(|at| nearest(rect, eq, at)) {
            eq.bands[band].gain = 0.0;
        }
    }
    if response.hovered() {
        // Taken, so the mixer around the graph does not scroll as well.
        let scroll = ui.input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta.y));
        let band = &mut eq.bands[chosen];
        band.q = (band.q * (scroll * SCROLL_RATE).exp()).clamp(EQ_MIN_Q, EQ_MAX_Q);
    }
    ui.data_mut(|d| {
        d.insert_temp(chosen_id, chosen);
        d.insert_temp(held_id, held);
        d.insert_temp(grab_id, grab);
    });

    paint(ui, rect, eq, chosen);
    band_row(ui, eq, chosen_id, chosen, auto);
}

fn paint(ui: &egui::Ui, rect: Rect, eq: &EqFx, chosen: usize) {
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, crate::theme::ROUNDING, theme::WELL);
    let roomy = rect.width() >= ROOMY;
    if roomy {
        for gain in GAIN_MARKS {
            let y = gain_y(rect, gain);
            painter.hline(rect.x_range(), y, theme::stroke(1.0, theme::GRID_STRONG));
            painter.text(
                pos2(rect.left() + 3.0, y - 1.0),
                Align2::LEFT_BOTTOM,
                format!("{gain:+.0} dB"),
                crate::theme::font(crate::theme::SMALL),
                theme::TEXT_DIM,
            );
        }
    }
    let marks: &[(f32, &str)] = if roomy { &FINE_MARKS } else { &MARKS };
    for &(freq, label) in marks {
        let x = freq_x(rect, freq);
        painter.vline(x, rect.y_range(), theme::stroke(1.0, theme::GRID_STRONG));
        painter.text(
            pos2(x + 2.0, rect.bottom() - 1.0),
            Align2::LEFT_BOTTOM,
            label,
            crate::theme::font(crate::theme::SMALL),
            theme::TEXT_DIM,
        );
    }
    painter.hline(
        rect.x_range(),
        rect.center().y,
        theme::stroke(1.0, theme::TEXT_DIM),
    );
    let points = ((rect.width() / CURVE_SPACING) as usize).max(2);
    let curve: Vec<Pos2> = (0..=points)
        .map(|i| {
            let x = rect.left() + rect.width() * i as f32 / points as f32;
            let gain = eq_response_db(eq, DRAW_RATE, x_freq(rect, x));
            pos2(x, gain_y(rect, gain.clamp(-EQ_MAX_GAIN, EQ_MAX_GAIN)))
        })
        .collect();
    painter.add(egui::Shape::line(curve, theme::stroke(1.5, Color32::WHITE)));
    for band in 0..EQ_BANDS {
        let at = handle_pos(rect, eq, band);
        let colour = band_colour(band);
        // A stem from the middle line shows which way the band pulls.
        painter.line_segment(
            [pos2(at.x, rect.center().y), at],
            theme::stroke(1.0, colour.gamma_multiply(0.6)),
        );
        painter.circle_filled(at, HANDLE_RADIUS, colour);
        if band == chosen {
            painter.circle_stroke(at, HANDLE_RADIUS + 1.5, theme::stroke(1.5, Color32::WHITE));
        }
    }
}

/// Coloured buttons to choose a band, and exact settings for the chosen one.
fn band_row(
    ui: &mut egui::Ui,
    eq: &mut EqFx,
    chosen_id: egui::Id,
    chosen: usize,
    auto: &mut Automate,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        for band in 0..EQ_BANDS {
            let (rect, response) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::click());
            ui.painter()
                .rect_filled(rect, crate::theme::ROUNDING, band_colour(band));
            if band == chosen {
                ui.painter().rect_stroke(
                    rect,
                    crate::theme::ROUNDING,
                    theme::stroke(1.5, Color32::WHITE),
                );
            }
            if response
                .on_hover_text(format!("Band {}", band + 1))
                .clicked()
            {
                ui.data_mut(|d| d.insert_temp(chosen_id, band));
            }
        }
        let band = &mut eq.bands[chosen];
        egui::ComboBox::from_id_salt("eq_shape")
            .selected_text(band.shape.label())
            .width(78.0)
            .show_ui(ui, |ui| {
                for shape in EqShape::ALL {
                    crate::widgets::pick_value(ui, &mut band.shape, shape, shape.label());
                }
            });
    });
    ui.horizontal(|ui| {
        let band = &mut eq.bands[chosen];
        let freq_speed = band.freq * 0.01;
        let [freq, gain, width] = FxParam::eq_band(chosen);
        let response = ui.add(
            egui::DragValue::new(&mut band.freq)
                .range(EQ_MIN_FREQ..=EQ_MAX_FREQ)
                .speed(freq_speed)
                .max_decimals(0)
                .suffix(" Hz"),
        );
        auto.menu(&response.on_hover_text("Frequency"), freq);
        let response = ui.add(
            egui::DragValue::new(&mut band.gain)
                .range(-EQ_MAX_GAIN..=EQ_MAX_GAIN)
                .speed(0.1)
                .max_decimals(1)
                .suffix(" dB"),
        );
        auto.menu(&response.on_hover_text("Boost or cut"), gain);
        let response = ui.add(
            egui::DragValue::new(&mut band.q)
                .range(EQ_MIN_Q..=EQ_MAX_Q)
                .speed(0.02)
                .max_decimals(2)
                .prefix("Q "),
        );
        let response = response.on_hover_text("Width: low is broad, high is narrow");
        auto.menu(&response, width);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const RECT: Rect = Rect::from_min_max(pos2(10.0, 20.0), pos2(220.0, 130.0));

    #[test]
    fn the_graph_maps_frequency_and_gain_both_ways() {
        for freq in [20.0, 440.0, 20_000.0] {
            assert!((x_freq(RECT, freq_x(RECT, freq)) / freq - 1.0).abs() < 1e-3);
        }
        for gain in [-18.0, 0.0, 7.5, 18.0] {
            assert!((y_gain(RECT, gain_y(RECT, gain)) - gain).abs() < 1e-3);
        }
        assert_eq!(y_gain(RECT, -500.0), EQ_MAX_GAIN);
        assert_eq!(x_freq(RECT, -500.0), EQ_MIN_FREQ);
    }

    #[test]
    fn the_nearest_handle_within_reach_is_taken() {
        let eq = EqFx::default();
        let third = handle_pos(RECT, &eq, 2);
        assert_eq!(nearest(RECT, &eq, third + vec2(3.0, -4.0)), Some(2));
        assert_eq!(nearest(RECT, &eq, third + vec2(0.0, 40.0)), None);
    }
}
