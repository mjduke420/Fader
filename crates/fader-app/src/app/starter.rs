//! The project a new session opens with.

use fader_core::{library, Channel, Clip, Instrument, Note, Project, TICKS_PER_STEP};
use fader_engine::kit;
use std::path::PathBuf;

/// Finds one of Fader's own sounds in the library folders.
pub(super) fn kit_sample(library: &[PathBuf], name: &str) -> Option<PathBuf> {
    let sound = kit::sound(name)?;
    library
        .iter()
        .map(|root| sound.path_in(root))
        .find(|path| path.is_file())
        .or_else(|| library::find_by_name(library, &sound.file_name()))
}

/// The project a new session starts with: Fader's own drum kit, a synth,
/// and a simple beat so pressing play makes sound straight away.
pub fn starter_project(library: &[PathBuf]) -> Project {
    const DRUMS: [(&str, &str, &[u32]); 4] = [
        ("Kick", "Kick", &[0, 4, 8, 12]),
        ("Snare", "Snare", &[4, 12]),
        ("Hat", "Closed Hat", &[2, 6, 10, 14]),
        ("Open hat", "Open Hat", &[]),
    ];
    const BASS: [(u32, u8); 4] = [(0, 36), (3, 36), (6, 39), (10, 34)];

    let mut project = Project::new();
    for (name, sound, steps) in DRUMS {
        let mut channel = Channel::sampler(name, kit_sample(library, sound));
        channel.mixer_track = 1;
        if let Instrument::Sampler(params) = &mut channel.instrument {
            // The closed hat stops the open one, as on a real kit.
            params.cut = u8::from(name.to_lowercase().contains("hat"));
        }
        let index = project.add_channel(channel);
        for &step in steps {
            project.toggle_step(0, index, step);
        }
    }
    let mut synth = Channel::synth("Synth");
    synth.mixer_track = 2;
    let synth = project.add_channel(synth);
    for (step, pitch) in BASS {
        let note = Note {
            start: step * TICKS_PER_STEP,
            len: 2 * TICKS_PER_STEP,
            pitch,
            vel: 100,
            pan: 0.0,
            slide: false,
        };
        project.patterns[0].notes_mut(synth).push(note);
    }
    project.mixer[1].name = "Drums".to_string();
    project.mixer[2].name = "Synth".to_string();
    project.clips = (0..4)
        .map(|bar| Clip {
            pattern: 0,
            track: 0,
            bar,
        })
        .collect();
    project
}
