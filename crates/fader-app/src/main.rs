//! Fader: a pattern-based digital audio workstation.

mod app;
mod audio;
mod audio_clips;
mod automation_clips;
mod browser;
mod config;
mod eq_editor;
mod eraser;
mod flkey;
mod gauges;
mod input;
mod inputs;
mod instruments;
mod katana_panel;
mod keys;
mod live;
mod live_control;
mod mic_test;
mod mixer;
mod mixer_fx;
mod note_lane;
mod panels;
mod piano_roll;
mod playlist;
mod plugin_panel;
mod plugin_rack;
mod plugins;
mod rack;
mod record;
mod recorder;
mod sample_editor;
mod stretcher;
mod theme;
mod toolbar;
mod voice;
mod waveform;
mod widgets;
mod workspace;
mod write;

use std::path::PathBuf;

fn main() -> eframe::Result {
    // `--screenshot <file.png>` saves a picture of the window and exits; used
    // to check the interface without a person at the screen.
    // `--midi-log <file.txt>` writes every MIDI message received to a file,
    // to find out what a controller's buttons send.
    let args: Vec<String> = std::env::args().collect();
    // Fader runs itself with this to look inside a plugin file, so that one
    // that crashes takes only that copy with it.
    if let [_, flag, file] = args.as_slice() {
        if flag == fader_plugin::scan::SCAN_FLAG {
            println!("{}", fader_plugin::scan::answer(file.as_ref()));
            std::process::exit(0);
        }
    }
    let path_after = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .map(PathBuf::from)
    };
    let screenshot = path_after("--screenshot");
    let midi_log = path_after("--midi-log");
    // `--open <project.fader>` opens a project at start.
    let project = path_after("--open");
    // `--workspace <name>` starts in one: write, arrange, mix, record, live.
    let workspace = path_after("--workspace")
        .and_then(|name| workspace::Workspace::from_name(&name.to_string_lossy()));
    // `--live` is short for `--workspace live`.
    let live = args.iter().any(|a| a == "--live");
    // `--voice` starts in Record with the microphone on.
    let voice = args.iter().any(|a| a == "--voice");
    // `--guitar` starts in Record with the amp on.
    let guitar = args.iter().any(|a| a == "--guitar");
    // `--mic-test` opens the microphone test.
    let mic_test = args.iter().any(|a| a == "--mic-test");

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Fader")
            // Matches fader.desktop, so the dock groups the window with
            // its pinned icon (see tools/install-desktop.sh).
            .with_app_id("fader")
            .with_inner_size([1500.0, 900.0])
            .with_min_inner_size([1340.0, 720.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Fader",
        options,
        Box::new(move |cc| {
            let mut app = app::FaderApp::new(cc, screenshot, midi_log);
            if let Some(project) = project {
                app.open_path(project);
            }
            if live {
                app.go(workspace::Workspace::Live);
            } else if voice || guitar {
                app.go(workspace::Workspace::Record);
            } else if let Some(workspace) = workspace {
                app.go(workspace);
            }
            if voice {
                app.toggle_voice();
            }
            if guitar {
                app.toggle_guitar();
            }
            if mic_test {
                app.toggle_mic_test();
            }
            Ok(Box::new(app))
        }),
    )
}
