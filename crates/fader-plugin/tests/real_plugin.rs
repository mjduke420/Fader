//! Runs against a real plugin, so it needs one: point `FADER_TEST_CLAP` at
//! Surge XT's `.clap` file, with its sounds installed.
//!
//! ```text
//! FADER_TEST_CLAP=~/.clap/Surge\ XT.clap cargo test -p fader-plugin -- --ignored
//! ```

use fader_core::{Channel, Note, Project, TICKS_PER_STEP};
use fader_engine::{render_with_plugins, PluginEvent, PluginEventKind, PluginSlot, Snapshot};
use fader_plugin::{scan, Found, Plugin, Sound};
use std::path::Path;

const RATE: u32 = 48_000;

fn found() -> Found {
    let file = std::env::var("FADER_TEST_CLAP").expect("set FADER_TEST_CLAP");
    let said = scan::answer(Path::new(&file));
    let json = said.split_once(' ').unwrap().1;
    let plugins: Result<Vec<Found>, String> = serde_json::from_str(json).unwrap();
    plugins.unwrap().remove(0)
}

fn sound<'a>(found: &'a Found, category: &str) -> &'a Sound {
    let mut sounds = found.sounds.iter();
    sounds.find(|s| s.category == category).unwrap()
}

/// Four held notes of a tune, one a beat.
fn project() -> Project {
    let mut project = Project::new();
    project.add_channel(Channel::plugin("Lead", "surge", "Surge"));
    let notes = [57, 60, 64, 69].iter().enumerate();
    *project.patterns[0].notes_mut(0) = notes
        .map(|(beat, &pitch)| Note {
            start: beat as u32 * 4 * TICKS_PER_STEP,
            len: 3 * TICKS_PER_STEP,
            pitch,
            vel: 110,
            pan: 0.0,
            slide: false,
        })
        .collect();
    project
}

fn render(plugin: &mut Plugin) -> Vec<f32> {
    let slots = vec![Box::new(PluginSlot::new(1, plugin.start().unwrap()))];
    let snapshot = Snapshot::new(project(), vec![None]);
    let (audio, back) = render_with_plugins(snapshot, RATE, false, 0, 1.0, slots);
    for slot in back {
        plugin.stop(slot.into_node());
    }
    audio
}

fn rms(audio: &[f32]) -> f32 {
    (audio.iter().map(|x| x * x).sum::<f32>() / audio.len() as f32).sqrt()
}

#[test]
#[ignore = "needs a real plugin"]
fn a_real_plugin_lists_loads_plays_and_remembers() {
    let found = found();
    println!(
        "{} by {}: {} sounds",
        found.name,
        found.vendor,
        found.sounds.len()
    );
    assert!(found.instrument && found.sounds.len() > 100);

    let mut plugin = Plugin::load(&found, RATE).unwrap();
    let params = plugin.params();
    println!("{} controls, first {:?}", params.len(), params[0]);
    assert!(params.len() > 50);

    let plain = render(&mut plugin);
    println!("starting sound rms {:.4}", rms(&plain));
    assert!(rms(&plain) > 0.005);

    // A sound from its library, saved from one copy and put into another.
    let bass = sound(&found, "Basses");
    println!("loading {bass:?}");
    plugin.load_sound(bass).unwrap();
    // A copy that has been playing changes over in the background, so what
    // it plays first is not yet the new sound in full.
    render(&mut plugin);
    let first = render(&mut plugin);
    plugin.poll();
    let saved = plugin.save().unwrap();
    let mut copy = Plugin::load(&found, RATE).unwrap();
    copy.restore(&saved).unwrap();
    let second = render(&mut copy);
    println!(
        "{} bytes; rms {:.4} and {:.4}",
        saved.len(),
        rms(&first),
        rms(&second)
    );
    assert!((rms(&first) / rms(&second) - 1.0).abs() < 0.1);
    let moved = plugin
        .params()
        .iter()
        .zip(copy.params())
        .filter(|(a, b)| a.id != b.id || (a.value - b.value).abs() > 1e-6)
        .count();
    assert_eq!(moved, 0, "every control came back");
}

#[test]
#[ignore = "needs a real plugin"]
fn a_control_can_be_moved_and_keeps_its_place() {
    let found = found();
    let mut plugin = Plugin::load(&found, RATE).unwrap();
    let mut node = plugin.start().unwrap();
    let volume = plugin
        .params()
        .into_iter()
        .find(|p| p.name == "Global Volume" || p.name == "Volume")
        .expect("a volume");
    println!(
        "{volume:?} reads {:?}",
        plugin.param_text(volume.id, volume.value)
    );
    let on = PluginEvent {
        at: 0,
        kind: PluginEventKind::NoteOn {
            key: 60,
            velocity: 0.8,
        },
    };
    let mut out = [0.0f32; 128];
    let mut play = |events: &[PluginEvent], blocks: usize| {
        let mut all = Vec::new();
        for block in 0..blocks {
            node.process(120.0, if block == 0 { events } else { &[] }, &mut out);
            all.extend_from_slice(&out);
        }
        rms(&all[all.len() / 2..])
    };
    let loud = play(&[on], 300);
    assert!(plugin.set_param(volume.id, volume.min));
    let quiet = play(&[], 300);
    println!("loud {loud:.4}, turned down {quiet:.6}");
    assert!(loud > 0.005 && quiet < loud * 0.05);
    let now = plugin
        .params()
        .into_iter()
        .find(|p| p.id == volume.id)
        .unwrap();
    assert!((now.value - volume.min).abs() < 1e-6);
    plugin.stop(node);
}

#[test]
#[ignore = "needs a real plugin"]
fn every_nth_sound_plays_cleanly() {
    let found = found();
    let (mut silent, mut tried) = (Vec::new(), 0);
    for sound in found.sounds.iter().step_by(97) {
        // A copy each, as an export has: one that is already playing takes
        // a moment to change over, and this renders faster than that.
        let mut plugin = Plugin::load(&found, RATE).unwrap();
        plugin.load_sound(sound).unwrap_or_else(|e| panic!("{e}"));
        let audio = render(&mut plugin);
        assert!(audio.iter().all(|x| x.is_finite()), "{sound:?}");
        tried += 1;
        if rms(&audio) < 1e-4 {
            silent.push(sound.name.clone());
        }
    }
    println!("{tried} sounds; silent: {silent:?}");
    assert!(silent.is_empty());
}

#[test]
#[ignore = "needs a real plugin"]
fn a_control_reads_back_where_it_was_put() {
    let found = found();
    // This one has a macro that works both ways, which Surge reads back on
    // another scale than it is set on.
    let sound = found.sounds.iter().find(|s| s.name == "Hook FM").unwrap();
    let mut plugin = Plugin::load(&found, RATE).unwrap();
    plugin.load_sound(sound).unwrap();
    let mut node = plugin.start().unwrap();
    let mut out = [0.0f32; 128];
    for value in [0.1, 0.5, 0.9] {
        for index in 0..8 {
            let id = plugin.params()[index].id;
            assert!(plugin.set_param(id, value));
        }
        for _ in 0..400 {
            node.process(120.0, &[], &mut out);
        }
        for param in &plugin.params()[..8] {
            assert!((param.value - value).abs() < 1e-3, "{param:?} for {value}");
        }
    }
    plugin.stop(node);
}
