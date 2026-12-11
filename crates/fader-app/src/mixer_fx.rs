//! A mixer track's effects, one line each: a switch, the effect's name and a
//! short summary. Clicking the name opens the effect's controls in a window
//! of its own, which stays with the track it was opened for.

use crate::app::FaderApp;
use crate::{eq_editor, theme, widgets};
use eframe::egui::{self, vec2, RichText, Slider};
use fader_core::{
    AmpFx, TrackFx, AMP_GATE_MAX, AMP_GATE_OFF, AMP_LEVEL_MAX, AMP_LEVEL_MIN, AMP_TONE_RANGE,
    CRUSH_MAX_BITS, CRUSH_MAX_RATE, CRUSH_MIN_BITS, CRUSH_MIN_RATE,
};

const EQ_WINDOW_SIZE: [f32; 2] = [680.0, 400.0];
const EQ_WINDOW_MIN: [f32; 2] = [360.0, 240.0];
/// Height of the band buttons and settings under the EQ graph.
const EQ_ROWS_HEIGHT: f32 = 56.0;
const FX_WINDOW_WIDTH: f32 = 280.0;
/// A band moved less than this many dB counts as flat in the summary.
const FLAT_DB: f32 = 0.05;

/// An effect in a mixer track's chain, in the order sound passes through.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FxKind {
    Amp,
    Eq,
    Filter,
    Crush,
    Delay,
    Reverb,
}

impl FxKind {
    pub const ALL: [FxKind; 6] = [
        FxKind::Amp,
        FxKind::Eq,
        FxKind::Filter,
        FxKind::Crush,
        FxKind::Delay,
        FxKind::Reverb,
    ];

    pub fn title(self) -> &'static str {
        match self {
            FxKind::Amp => crate::plugins::AMP_NAME,
            FxKind::Eq => "Parametric EQ",
            FxKind::Filter => "Low-pass filter",
            FxKind::Crush => "Bitcrusher",
            FxKind::Delay => "Delay",
            FxKind::Reverb => "Reverb",
        }
    }

    fn switch(self, fx: &mut TrackFx) -> &mut bool {
        match self {
            FxKind::Amp => &mut fx.amp.on,
            FxKind::Eq => &mut fx.eq.on,
            FxKind::Filter => &mut fx.filter.on,
            FxKind::Crush => &mut fx.crush.on,
            FxKind::Delay => &mut fx.delay.on,
            FxKind::Reverb => &mut fx.reverb.on,
        }
    }

    /// A few words on the effect's main setting, shown beside its name.
    pub fn summary(self, fx: &TrackFx) -> String {
        match self {
            FxKind::Amp => format!("gain {:.0}%", fx.amp.gain * 100.0),
            FxKind::Eq => {
                let moved = fx
                    .eq
                    .bands
                    .iter()
                    .filter(|b| b.gain.abs() > FLAT_DB)
                    .count();
                format!("{moved} of {} bands", fx.eq.bands.len())
            }
            FxKind::Filter => format!("{:.0} Hz", fx.filter.cutoff),
            FxKind::Crush => format!("{:.0} bits", fx.crush.bits),
            FxKind::Delay => format!("{} steps", fx.delay.steps),
            FxKind::Reverb => format!("mix {:.0}%", fx.reverb.mix * 100.0),
        }
    }
}

/// Opens an effect's window for a track, or closes it if it is open.
pub fn toggle_window(open: &mut Vec<(usize, FxKind)>, track: usize, kind: FxKind) {
    if let Some(at) = open.iter().position(|&w| w == (track, kind)) {
        open.remove(at);
    } else {
        open.push((track, kind));
    }
}

/// The selected track's effects as a list, one line each.
pub fn list(app: &mut FaderApp, ui: &mut egui::Ui) {
    let track = app.view.mixer_selected;
    let mut clicked = None;
    let Some(settings) = app.project.mixer.get_mut(track) else {
        return;
    };
    for kind in FxKind::ALL {
        let is_open = app.view.fx_windows.contains(&(track, kind));
        ui.horizontal(|ui| {
            ui.checkbox(kind.switch(&mut settings.fx), "");
            let name = RichText::new(kind.title()).strong();
            if ui
                .selectable_label(is_open, name)
                .on_hover_text("Open its controls")
                .clicked()
            {
                clicked = Some(kind);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let summary = kind.summary(&settings.fx);
                ui.label(RichText::new(summary).color(theme::TEXT_DIM).small());
            });
        });
    }
    if let Some(kind) = clicked {
        toggle_window(&mut app.view.fx_windows, track, kind);
    }
}

/// Every open effect window, each for the track it was opened on.
pub fn windows(app: &mut FaderApp, ctx: &egui::Context) {
    let open = std::mem::take(&mut app.view.fx_windows);
    let mut still_open = Vec::with_capacity(open.len());
    for (track, kind) in open {
        let Some(settings) = app.project.mixer.get_mut(track) else {
            continue;
        };
        let mut keep = true;
        let title = format!("{} · {}", kind.title(), settings.name);
        let mut window = egui::Window::new(title)
            .id(egui::Id::new(("fx_window", track, kind)))
            .open(&mut keep)
            .resizable(kind == FxKind::Eq);
        window = if kind == FxKind::Eq {
            window.default_size(EQ_WINDOW_SIZE).min_size(EQ_WINDOW_MIN)
        } else {
            window.default_width(FX_WINDOW_WIDTH)
        };
        window.show(ctx, |ui| {
            ui.push_id(("fx", track, kind), |ui| {
                controls(ui, kind, &mut settings.fx)
            });
        });
        if keep {
            still_open.push((track, kind));
        }
    }
    app.view.fx_windows = still_open;
}

fn controls(ui: &mut egui::Ui, kind: FxKind, fx: &mut TrackFx) {
    ui.checkbox(kind.switch(fx), "On");
    let on = *kind.switch(fx);
    ui.add_enabled_ui(on, |ui| match kind {
        FxKind::Amp => amp_controls(ui, &mut fx.amp),
        FxKind::Eq => {
            let room = ui.available_size();
            let graph = vec2(room.x, (room.y - EQ_ROWS_HEIGHT).max(120.0));
            eq_editor::show(ui, &mut fx.eq, graph);
        }
        FxKind::Filter => {
            ui.add(
                Slider::new(&mut fx.filter.cutoff, 40.0..=18_000.0)
                    .logarithmic(true)
                    .suffix(" Hz")
                    .text("Cutoff"),
            );
            ui.add(Slider::new(&mut fx.filter.resonance, 0.0..=1.0).text("Resonance"));
        }
        FxKind::Crush => {
            let crush = &mut fx.crush;
            ui.add(
                Slider::new(&mut crush.bits, CRUSH_MIN_BITS..=CRUSH_MAX_BITS)
                    .fixed_decimals(1)
                    .text("Bits"),
            );
            ui.add(
                Slider::new(&mut crush.rate, CRUSH_MIN_RATE..=CRUSH_MAX_RATE)
                    .logarithmic(true)
                    .fixed_decimals(0)
                    .suffix(" Hz")
                    .text("Rate"),
            );
            ui.add(Slider::new(&mut crush.mix, 0.0..=1.0).text("Mix"));
        }
        FxKind::Delay => {
            let delay = &mut fx.delay;
            ui.add(
                Slider::new(&mut delay.steps, 1..=16)
                    .suffix(" steps")
                    .text("Time"),
            );
            ui.add(Slider::new(&mut delay.feedback, 0.0..=0.9).text("Feedback"));
            ui.add(Slider::new(&mut delay.mix, 0.0..=1.0).text("Mix"));
        }
        FxKind::Reverb => {
            let reverb = &mut fx.reverb;
            ui.add(Slider::new(&mut reverb.size, 0.0..=1.0).text("Size"));
            ui.add(Slider::new(&mut reverb.damp, 0.0..=1.0).text("Damping"));
            ui.add(Slider::new(&mut reverb.mix, 0.0..=1.0).text("Mix"));
        }
    });
}

/// The guitar amp: gate, pedal, preamp, tone stack, power amp and cab.
fn amp_controls(ui: &mut egui::Ui, amp: &mut AmpFx) {
    egui::ComboBox::from_id_salt("amp-preset")
        .selected_text("Preset")
        .width(110.0)
        .show_ui(ui, |ui| {
            for (name, preset) in AmpFx::presets() {
                if ui.selectable_label(false, name).clicked() {
                    *amp = preset;
                }
            }
        });
    ui.horizontal(|ui| {
        widgets::knob(ui, &mut amp.boost, 0.0..=1.0, 0.0, "Boost");
        widgets::knob(ui, &mut amp.gain, 0.0..=1.0, 0.5, "Gain");
        widgets::knob(ui, &mut amp.presence, 0.0..=1.0, 0.4, "Presence");
    });
    let tone = -AMP_TONE_RANGE..=AMP_TONE_RANGE;
    for (value, label) in [
        (&mut amp.bass, "Bass"),
        (&mut amp.mid, "Mid"),
        (&mut amp.treble, "Treble"),
    ] {
        ui.add(Slider::new(value, tone.clone()).suffix(" dB").text(label));
    }
    ui.add(
        Slider::new(&mut amp.gate, AMP_GATE_OFF..=AMP_GATE_MAX)
            .suffix(" dB")
            .text("Gate"),
    )
    .on_hover_text("Silences hiss below this level; all the way left is off");
    ui.add(
        Slider::new(&mut amp.level, AMP_LEVEL_MIN..=AMP_LEVEL_MAX)
            .suffix(" dB")
            .text("Level"),
    );
    ui.checkbox(&mut amp.cab, "4x12 cabinet");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicking_an_effect_opens_its_window_and_clicking_again_closes_it() {
        let mut open = Vec::new();
        toggle_window(&mut open, 2, FxKind::Delay);
        toggle_window(&mut open, 3, FxKind::Delay);
        assert_eq!(open, vec![(2, FxKind::Delay), (3, FxKind::Delay)]);
        toggle_window(&mut open, 2, FxKind::Delay);
        assert_eq!(open, vec![(3, FxKind::Delay)]);
    }

    #[test]
    fn each_effect_sums_up_its_main_setting() {
        let mut fx = fader_core::MixTrack::new("Insert 1").fx;
        fx.delay.steps = 3;
        fx.filter.cutoff = 2_000.0;
        assert_eq!(FxKind::Delay.summary(&fx), "3 steps");
        assert_eq!(FxKind::Filter.summary(&fx), "2000 Hz");
        for kind in FxKind::ALL {
            assert!(!kind.summary(&fx).is_empty(), "{kind:?}");
        }
    }
}
