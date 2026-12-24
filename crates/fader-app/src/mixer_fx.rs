//! A mixer track's effects, one line each: a switch, the effect's name and a
//! short summary. Clicking the name opens the effect's controls in a window
//! of its own, which stays with the track it was opened for.

use crate::app::FaderApp;
use crate::{eq_editor, theme, widgets};
use eframe::egui::{self, vec2, RichText, Slider};
use fader_core::dynamics::{
    DUCK_MAX_RELEASE, DUCK_MIN_RELEASE, LIMITER_MAX_GAIN_DB, LIMITER_MAX_RELEASE,
    LIMITER_MIN_CEILING_DB, LIMITER_MIN_RELEASE, OTT_MAX_GAIN_DB, OTT_MAX_TIME, OTT_MIN_TIME,
    SATURATE_MAX_DRIVE_DB, SATURATE_MAX_LEVEL_DB, SATURATE_MIN_LEVEL_DB,
};
use fader_core::{
    AmpFx, AutoTarget, DuckFx, FilterKind, FxParam, LimiterFx, SaturatorKind, TrackFx,
    AMP_GATE_MAX, AMP_GATE_OFF, AMP_LEVEL_MAX, AMP_LEVEL_MIN, AMP_TONE_RANGE, CRUSH_MAX_BITS,
    CRUSH_MAX_RATE, CRUSH_MIN_BITS, CRUSH_MIN_RATE,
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
    Crush,
    Saturate,
    Filter,
    Ott,
    Delay,
    Reverb,
    Duck,
    Limiter,
}

impl FxKind {
    pub const ALL: [FxKind; 10] = [
        FxKind::Amp,
        FxKind::Eq,
        FxKind::Crush,
        FxKind::Saturate,
        FxKind::Filter,
        FxKind::Ott,
        FxKind::Delay,
        FxKind::Reverb,
        FxKind::Duck,
        FxKind::Limiter,
    ];

    pub fn title(self) -> &'static str {
        match self {
            FxKind::Amp => crate::plugins::AMP_NAME,
            FxKind::Eq => "Parametric EQ",
            FxKind::Filter => "Filter",
            FxKind::Crush => "Bitcrusher",
            FxKind::Saturate => "Saturator",
            FxKind::Ott => "OTT",
            FxKind::Delay => "Delay",
            FxKind::Reverb => "Reverb",
            FxKind::Duck => "Ducker",
            FxKind::Limiter => "Limiter",
        }
    }

    /// Its on/off switch, as automation knows it.
    fn on_param(self) -> FxParam {
        match self {
            FxKind::Amp => FxParam::AmpOn,
            FxKind::Eq => FxParam::EqOn,
            FxKind::Filter => FxParam::FilterOn,
            FxKind::Crush => FxParam::CrushOn,
            FxKind::Saturate => FxParam::SaturateOn,
            FxKind::Ott => FxParam::OttOn,
            FxKind::Delay => FxParam::DelayOn,
            FxKind::Reverb => FxParam::ReverbOn,
            FxKind::Duck => FxParam::DuckOn,
            FxKind::Limiter => FxParam::LimiterOn,
        }
    }

    fn switch(self, fx: &mut TrackFx) -> &mut bool {
        match self {
            FxKind::Amp => &mut fx.amp.on,
            FxKind::Eq => &mut fx.eq.on,
            FxKind::Filter => &mut fx.filter.on,
            FxKind::Crush => &mut fx.crush.on,
            FxKind::Saturate => &mut fx.saturate.on,
            FxKind::Ott => &mut fx.ott.on,
            FxKind::Delay => &mut fx.delay.on,
            FxKind::Reverb => &mut fx.reverb.on,
            FxKind::Duck => &mut fx.duck.on,
            FxKind::Limiter => &mut fx.limiter.on,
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
            FxKind::Filter => {
                format!("{} {:.0} Hz", fx.filter.kind.label(), fx.filter.cutoff)
            }
            FxKind::Crush => format!("{:.0} bits", fx.crush.bits),
            FxKind::Saturate => format!("drive {:.0} dB", fx.saturate.drive_db),
            FxKind::Ott => format!("depth {:.0}%", fx.ott.depth * 100.0),
            FxKind::Delay => format!("{} steps", fx.delay.steps),
            FxKind::Reverb => format!("mix {:.0}%", fx.reverb.mix * 100.0),
            FxKind::Duck => match fx.duck.source {
                Some(channel) => format!("dips on channel {}", channel + 1),
                None => "dips every beat".to_string(),
            },
            FxKind::Limiter => format!("ceiling {:.1} dB", fx.limiter.ceiling_db),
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

/// Gives the controls of one track's effects their "Automate" menus, and
/// remembers what was asked for.
pub struct Automate {
    track: usize,
    wanted: Option<AutoTarget>,
}

impl Automate {
    pub fn menu(&mut self, response: &egui::Response, param: FxParam) {
        let target = AutoTarget::Fx(self.track, param);
        widgets::automate_menu(response, target, &mut self.wanted);
    }

    fn slide(&mut self, ui: &mut egui::Ui, slider: Slider, param: FxParam) -> egui::Response {
        let target = AutoTarget::Fx(self.track, param);
        widgets::automated(ui, slider, target, &mut self.wanted)
    }
}

/// Every open effect window, each for the track it was opened on.
pub fn windows(app: &mut FaderApp, ctx: &egui::Context) {
    let open = std::mem::take(&mut app.view.fx_windows);
    let channels: Vec<String> = app
        .project
        .channels
        .iter()
        .map(|c| c.name.clone())
        .collect();
    let mut still_open = Vec::with_capacity(open.len());
    let mut wanted = None;
    for (track, kind) in open {
        let Some(settings) = app.project.mixer.get_mut(track) else {
            continue;
        };
        let mut keep = true;
        let mut automate = Automate {
            track,
            wanted: None,
        };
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
                controls(ui, kind, &mut settings.fx, &channels, &mut automate)
            });
        });
        wanted = wanted.or(automate.wanted);
        if keep {
            still_open.push((track, kind));
        }
    }
    app.view.fx_windows = still_open;
    if let Some(target) = wanted {
        app.automate(target);
    }
}

fn controls(
    ui: &mut egui::Ui,
    kind: FxKind,
    fx: &mut TrackFx,
    channels: &[String],
    auto: &mut Automate,
) {
    let switch = ui.checkbox(kind.switch(fx), "On");
    auto.menu(&switch, kind.on_param());
    let on = *kind.switch(fx);
    ui.add_enabled_ui(on, |ui| match kind {
        FxKind::Amp => amp_controls(ui, &mut fx.amp, auto),
        FxKind::Eq => {
            let room = ui.available_size();
            let graph = vec2(room.x, (room.y - EQ_ROWS_HEIGHT).max(120.0));
            eq_editor::show(ui, &mut fx.eq, graph, auto);
        }
        FxKind::Filter => {
            ui.horizontal(|ui| {
                for kind in FilterKind::ALL {
                    ui.selectable_value(&mut fx.filter.kind, kind, kind.label());
                }
            });
            let cutoff = widgets::slider(ui, &mut fx.filter.cutoff, 40.0..=18_000.0)
                .logarithmic(true)
                .suffix(" Hz")
                .text("Cutoff");
            auto.slide(ui, cutoff, FxParam::FilterCutoff);
            let resonance =
                widgets::slider(ui, &mut fx.filter.resonance, 0.0..=1.0).text("Resonance");
            auto.slide(ui, resonance, FxParam::FilterResonance);
        }
        FxKind::Crush => {
            let crush = &mut fx.crush;
            let bits = widgets::slider(ui, &mut crush.bits, CRUSH_MIN_BITS..=CRUSH_MAX_BITS)
                .fixed_decimals(1)
                .text("Bits");
            auto.slide(ui, bits, FxParam::CrushBits);
            let rate = widgets::slider(ui, &mut crush.rate, CRUSH_MIN_RATE..=CRUSH_MAX_RATE)
                .logarithmic(true)
                .fixed_decimals(0)
                .suffix(" Hz")
                .text("Rate");
            auto.slide(ui, rate, FxParam::CrushRate);
            let mix = widgets::slider(ui, &mut crush.mix, 0.0..=1.0).text("Mix");
            auto.slide(ui, mix, FxParam::CrushMix);
        }
        FxKind::Saturate => {
            let saturate = &mut fx.saturate;
            ui.horizontal(|ui| {
                for kind in SaturatorKind::ALL {
                    ui.selectable_value(&mut saturate.kind, kind, kind.label());
                }
            });
            let drive = widgets::slider(ui, &mut saturate.drive_db, 0.0..=SATURATE_MAX_DRIVE_DB)
                .suffix(" dB")
                .text("Drive");
            auto.slide(ui, drive, FxParam::SaturateDrive)
                .on_hover_text("More drive adds more harmonics: weight on an 808, bite on a reese");
            let range = SATURATE_MIN_LEVEL_DB..=SATURATE_MAX_LEVEL_DB;
            let level = widgets::slider(ui, &mut saturate.level_db, range)
                .suffix(" dB")
                .text("Level");
            auto.slide(ui, level, FxParam::SaturateLevel);
            let mix = widgets::slider(ui, &mut saturate.mix, 0.0..=1.0).text("Mix");
            auto.slide(ui, mix, FxParam::SaturateMix);
        }
        FxKind::Ott => {
            let ott = &mut fx.ott;
            let depth = widgets::slider(ui, &mut ott.depth, 0.0..=1.0).text("Depth");
            auto.slide(ui, depth, FxParam::OttDepth).on_hover_text(
                "Pushes loud parts down and pulls quiet ones up in three bands: dense and bright. 20 to 40% is plenty for most sounds",
            );
            let time = widgets::slider(ui, &mut ott.time, OTT_MIN_TIME..=OTT_MAX_TIME)
                .logarithmic(true)
                .text("Time");
            auto.slide(ui, time, FxParam::OttTime)
                .on_hover_text("Lower follows the sound faster");
            for (value, label, param) in [
                (&mut ott.low_db, "Low", FxParam::OttLow),
                (&mut ott.mid_db, "Mid", FxParam::OttMid),
                (&mut ott.high_db, "High", FxParam::OttHigh),
            ] {
                let gain = widgets::slider(ui, value, -OTT_MAX_GAIN_DB..=OTT_MAX_GAIN_DB)
                    .suffix(" dB")
                    .text(label);
                auto.slide(ui, gain, param);
            }
        }
        FxKind::Delay => {
            let delay = &mut fx.delay;
            let time = widgets::slider(ui, &mut delay.steps, 1..=16)
                .suffix(" steps")
                .text("Time");
            auto.slide(ui, time, FxParam::DelayTime);
            let feedback = widgets::slider(ui, &mut delay.feedback, 0.0..=0.9).text("Feedback");
            auto.slide(ui, feedback, FxParam::DelayFeedback);
            let mix = widgets::slider(ui, &mut delay.mix, 0.0..=1.0).text("Mix");
            auto.slide(ui, mix, FxParam::DelayMix);
        }
        FxKind::Reverb => {
            let reverb = &mut fx.reverb;
            for (value, label, param) in [
                (&mut reverb.size, "Size", FxParam::ReverbSize),
                (&mut reverb.damp, "Damping", FxParam::ReverbDamp),
                (&mut reverb.mix, "Mix", FxParam::ReverbMix),
            ] {
                auto.slide(ui, widgets::slider(ui, value, 0.0..=1.0).text(label), param);
            }
        }
        FxKind::Duck => duck_controls(ui, &mut fx.duck, channels, auto),
        FxKind::Limiter => limiter_controls(ui, &mut fx.limiter, auto),
    });
    ui.label(
        RichText::new("Right-click a control to automate it.")
            .color(theme::TEXT_DIM)
            .small(),
    );
}

/// The ducker: what triggers it, how deep, and how it comes back up.
fn duck_controls(ui: &mut egui::Ui, duck: &mut DuckFx, channels: &[String], auto: &mut Automate) {
    let name = |source: Option<usize>| match source {
        None => "Every beat".to_string(),
        Some(c) => channels.get(c).map_or_else(
            || format!("Channel {}", c + 1),
            |n| format!("{} · {}", c + 1, n),
        ),
    };
    ui.horizontal(|ui| {
        ui.label("Trigger");
        egui::ComboBox::from_id_salt("duck-source")
            .selected_text(name(duck.source))
            .width(160.0)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut duck.source, None, name(None));
                for c in 0..channels.len() {
                    ui.selectable_value(&mut duck.source, Some(c), name(Some(c)));
                }
            });
    })
    .response
    .on_hover_text(
        "Pick the kick: the track dips each time it plays, even if the kick itself is \
         muted on the mixer. Every beat pumps in time without one",
    );
    let depth = widgets::slider(ui, &mut duck.depth, 0.0..=1.0).text("Depth");
    auto.slide(ui, depth, FxParam::DuckDepth);
    let release = widgets::slider(ui, &mut duck.release, DUCK_MIN_RELEASE..=DUCK_MAX_RELEASE)
        .logarithmic(true)
        .suffix(" s")
        .text("Release");
    auto.slide(ui, release, FxParam::DuckRelease)
        .on_hover_text("How long it takes to come back up");
    let shape = widgets::slider(ui, &mut duck.shape, 0.0..=1.0).text("Shape");
    auto.slide(ui, shape, FxParam::DuckShape)
        .on_hover_text("Higher stays down longer, then swells back: more pump");
    curve_preview(ui, duck);
}

/// Draws how the ducker's level runs from the trigger to its release.
fn curve_preview(ui: &mut egui::Ui, duck: &DuckFx) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 3.0, theme::WELL);
    let points: Vec<egui::Pos2> = (0..=64)
        .map(|i| {
            let t = i as f32 / 64.0;
            let gain = duck.gain_after(t * duck.release);
            egui::pos2(
                rect.left() + t * rect.width(),
                rect.bottom() - gain * rect.height(),
            )
        })
        .collect();
    painter.add(egui::Shape::line(points, theme::stroke(1.5, theme::ACCENT)));
}

/// The limiter: boost into it, the ceiling and how fast it recovers.
fn limiter_controls(ui: &mut egui::Ui, limiter: &mut LimiterFx, auto: &mut Automate) {
    let gain = widgets::slider(ui, &mut limiter.gain_db, 0.0..=LIMITER_MAX_GAIN_DB)
        .suffix(" dB")
        .text("Gain");
    auto.slide(ui, gain, FxParam::LimiterGain)
        .on_hover_text("Turns the sound up into the limiter: louder, with the peaks held down");
    let ceiling = widgets::slider(ui, &mut limiter.ceiling_db, LIMITER_MIN_CEILING_DB..=0.0)
        .suffix(" dB")
        .text("Ceiling");
    auto.slide(ui, ceiling, FxParam::LimiterCeiling)
        .on_hover_text("No peak goes over this");
    let range = LIMITER_MIN_RELEASE..=LIMITER_MAX_RELEASE;
    let release = widgets::slider(ui, &mut limiter.release, range)
        .logarithmic(true)
        .suffix(" s")
        .text("Release");
    auto.slide(ui, release, FxParam::LimiterRelease);
}

/// The guitar amp: gate, pedal, preamp, tone stack, power amp and cab.
fn amp_controls(ui: &mut egui::Ui, amp: &mut AmpFx, auto: &mut Automate) {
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
        for (value, default, label, param) in [
            (&mut amp.boost, 0.0, "Boost", FxParam::AmpBoost),
            (&mut amp.gain, 0.5, "Gain", FxParam::AmpGain),
            (&mut amp.presence, 0.4, "Presence", FxParam::AmpPresence),
        ] {
            let knob = widgets::knob(ui, value, 0.0..=1.0, default, label);
            auto.menu(&knob, param);
        }
    });
    let tone = -AMP_TONE_RANGE..=AMP_TONE_RANGE;
    for (value, label, param) in [
        (&mut amp.bass, "Bass", FxParam::AmpBass),
        (&mut amp.mid, "Mid", FxParam::AmpMid),
        (&mut amp.treble, "Treble", FxParam::AmpTreble),
    ] {
        let slider = widgets::slider(ui, value, tone.clone())
            .suffix(" dB")
            .text(label);
        auto.slide(ui, slider, param);
    }
    let gate = widgets::slider(ui, &mut amp.gate, AMP_GATE_OFF..=AMP_GATE_MAX)
        .suffix(" dB")
        .text("Gate");
    auto.slide(ui, gate, FxParam::AmpGate)
        .on_hover_text("Silences hiss below this level; all the way left is off");
    let level = widgets::slider(ui, &mut amp.level, AMP_LEVEL_MIN..=AMP_LEVEL_MAX)
        .suffix(" dB")
        .text("Level");
    auto.slide(ui, level, FxParam::AmpLevel);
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
        assert_eq!(FxKind::Filter.summary(&fx), "Low-pass 2000 Hz");
        assert_eq!(FxKind::Duck.summary(&fx), "dips every beat");
        fx.duck.source = Some(0);
        assert_eq!(FxKind::Duck.summary(&fx), "dips on channel 1");
        assert_eq!(FxKind::Limiter.summary(&fx), "ceiling -0.3 dB");
        for kind in FxKind::ALL {
            assert!(!kind.summary(&fx).is_empty(), "{kind:?}");
        }
    }
}
