//! The guitar strip along the bottom, in every mode while an amp is
//! plugged in: its level, where it goes, and recording it as a new pattern.

use crate::app::FaderApp;
use crate::mic_test;
use crate::voice::{
    level_meter, mixer_picker, output_knobs, record_button, section, take_bars, timing,
    STRIP_HEIGHT,
};
use eframe::egui::{self, Button, RichText};
use fader_core::guitar::GuitarSettings;
use fader_engine::{Command, TakeProgress};

pub const COLOUR: egui::Color32 = egui::Color32::from_rgb(0xff, 0x8a, 0x5c);

pub fn show(app: &mut FaderApp, ctx: &egui::Context) {
    let Some(amp) = &mut app.guitar else {
        return;
    };
    amp.hear(app.shared.voice.take_peak());
    egui::TopBottomPanel::bottom("guitar")
        .exact_height(STRIP_HEIGHT)
        .show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal_top(|ui| {
                amp_section(app, ui);
                ui.separator();
                output_section(app, ui);
                ui.separator();
                record_section(app, ui);
            });
        });
}

fn amp_section(app: &mut FaderApp, ui: &mut egui::Ui) {
    let Some(amp) = &app.guitar else {
        return;
    };
    let (level, silent, lost) = (amp.level(), amp.is_silent(), amp.is_lost());
    let device = amp.device.clone();
    section(ui, 270.0, |ui| {
        ui.label(RichText::new("GUITAR").strong().color(COLOUR));
        level_meter(ui, level, app.project.guitar.gate);
        ui.add(egui::Label::new(RichText::new(&device).size(14.0)).truncate());
        // Not a fault: an amp's own noise gate sends exact silence at rest.
        let text = if lost {
            "Amp switched off: waiting for it"
        } else if silent {
            "No signal: play something"
        } else {
            "Amp level and input"
        };
        let tip = if silent {
            mic_test::AMP_SILENT_HELP
        } else {
            "See the amp's level and pick which input to use"
        };
        ui.horizontal(|ui| {
            let button = Button::new(RichText::new(text).small());
            if ui.add(button).on_hover_text(tip).clicked() {
                app.toggle_amp_test();
            }
            let label = RichText::new("Amp panel").small();
            if ui
                .toggle_value(&mut app.config.amp_panel, label)
                .on_hover_text("Shows a Katana MkII's own panel here, to turn its knobs, change presets and save them")
                .changed()
            {
                app.save_config();
            }
        });
    });
}

fn output_section(app: &mut FaderApp, ui: &mut egui::Ui) {
    let default = GuitarSettings::default();
    let guitar = &mut app.project.guitar;
    output_knobs(
        ui,
        (&mut guitar.gate, default.gate),
        (&mut guitar.level, default.level),
        "How loud the guitar is, now and in the recorded pattern",
    );
    section(ui, 170.0, |ui| {
        let tip = "The mixer track whose effects the guitar goes through, such as reverb";
        let project = &mut app.project;
        mixer_picker(ui, &project.mixer, &mut project.guitar.mixer_track, tip);
        let hear = ui
            .checkbox(&mut app.config.guitar_monitor, "Hear through Fader")
            .on_hover_text("Leave this off if you hear the amp itself, or you will hear the guitar twice. Tick it if the amp is turned down or you want Fader's effects.");
        if hear.changed() {
            app.send(Command::SetMonitor(app.config.guitar_monitor));
            app.save_config();
        }
    });
}

fn record_section(app: &mut FaderApp, ui: &mut egui::Ui) {
    section(ui, 200.0, |ui| {
        let progress = app.shared.voice.take.progress();
        let idle = progress == TakeProgress::Idle;
        take_bars(ui, idle, &mut app.project.guitar.take_bars);
        if record_button(ui, progress, "Record guitar", "Play in")
            .on_hover_text("Records the amp in stereo, in time with the music, and makes it a new pattern. Press again to cancel.")
            .clicked()
        {
            app.toggle_take();
        }
        let tip = "If recorded guitar plays late, raise this; if it plays early, lower it. It applies to the next take.";
        if timing(ui, &mut app.config.guitar_timing, tip) {
            app.save_config();
        }
    });
}
