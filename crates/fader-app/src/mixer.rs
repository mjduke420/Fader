//! The mixer: a master strip, eight inserts, and the selected track's effects.

use crate::app::FaderApp;
use crate::{theme, widgets};
use eframe::egui::{self, vec2, Button, RichText, Slider};
use fader_core::{TrackFx, MIXER_TRACKS};

const FADER_HEIGHT: f32 = 110.0;
const STRIP_WIDTH: f32 = 46.0;

pub fn show(app: &mut FaderApp, ctx: &egui::Context) {
    let mut open = app.view.show_mixer;
    egui::Window::new("Mixer")
        .open(&mut open)
        .default_pos([770.0, 410.0])
        .resizable(false)
        .show(ctx, |ui| {
            ui.horizontal_top(|ui| {
                for track in 0..MIXER_TRACKS {
                    ui.vertical(|ui| strip(app, ui, track));
                    if track == 0 {
                        ui.separator();
                    }
                }
                ui.separator();
                ui.vertical(|ui| effects(app, ui));
            });
        });
    app.view.show_mixer = open;
}

fn strip(app: &mut FaderApp, ui: &mut egui::Ui, track: usize) {
    ui.set_width(STRIP_WIDTH);
    let peak = app.peaks[track];
    let selected = app.view.mixer_selected == track;
    let Some(settings) = app.project.mixer.get_mut(track) else {
        return;
    };
    let name = Button::new(RichText::new(settings.name.as_str()).small())
        .selected(selected)
        .truncate();
    if ui.add_sized([STRIP_WIDTH, 18.0], name).clicked() {
        app.view.mixer_selected = track;
    }
    ui.horizontal(|ui| {
        widgets::meter(ui, peak, vec2(8.0, FADER_HEIGHT));
        ui.spacing_mut().slider_width = FADER_HEIGHT;
        ui.add(
            Slider::new(&mut settings.volume, 0.0..=1.25)
                .vertical()
                .show_value(false),
        )
        .on_hover_text(format!("Volume: {:.2}", settings.volume));
    });
    ui.horizontal(|ui| {
        widgets::knob(ui, &mut settings.pan, -1.0..=1.0, 0.0, "Pan");
        let mut on = !settings.mute;
        widgets::led(ui, &mut on, "Mute");
        settings.mute = !on;
    });
}

fn effects(app: &mut FaderApp, ui: &mut egui::Ui) {
    ui.set_width(210.0);
    let Some(settings) = app.project.mixer.get_mut(app.view.mixer_selected) else {
        return;
    };
    ui.horizontal(|ui| {
        ui.label(RichText::new("EFFECTS").color(theme::TEXT_DIM).small());
        ui.add(egui::TextEdit::singleline(&mut settings.name).desired_width(110.0));
    });
    let TrackFx {
        filter,
        delay,
        reverb,
    } = &mut settings.fx;
    ui.checkbox(&mut filter.on, "Low-pass filter");
    ui.add_enabled_ui(filter.on, |ui| {
        ui.add(
            Slider::new(&mut filter.cutoff, 40.0..=18_000.0)
                .logarithmic(true)
                .suffix(" Hz")
                .text("Cutoff"),
        );
        ui.add(Slider::new(&mut filter.resonance, 0.0..=1.0).text("Resonance"));
    });
    ui.checkbox(&mut delay.on, "Delay");
    ui.add_enabled_ui(delay.on, |ui| {
        ui.add(
            Slider::new(&mut delay.steps, 1..=16)
                .suffix(" steps")
                .text("Time"),
        );
        ui.add(Slider::new(&mut delay.feedback, 0.0..=0.9).text("Feedback"));
        ui.add(Slider::new(&mut delay.mix, 0.0..=1.0).text("Mix"));
    });
    ui.checkbox(&mut reverb.on, "Reverb");
    ui.add_enabled_ui(reverb.on, |ui| {
        ui.add(Slider::new(&mut reverb.size, 0.0..=1.0).text("Size"));
        ui.add(Slider::new(&mut reverb.damp, 0.0..=1.0).text("Damping"));
        ui.add(Slider::new(&mut reverb.mix, 0.0..=1.0).text("Mix"));
    });
}
