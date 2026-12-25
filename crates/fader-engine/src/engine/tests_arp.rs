//! The arpeggiator, from patterns and from held keys.

use super::*;
use fader_core::{Arp, Channel, Note, TICKS_PER_STEP};

const RATE: u32 = 48_000;
/// A step at 120 bpm.
const STEP: usize = 6_000;

fn project() -> Project {
    let mut p = Project::new();
    p.bpm = 120.0;
    p.mixer[0].fx.limiter.on = false;
    let mut channel = Channel::synth("Keys");
    channel.arp.on = true;
    p.add_channel(channel);
    p
}

fn note(pitch: u8) -> Note {
    Note {
        start: 0,
        len: 16 * TICKS_PER_STEP,
        pitch,
        vel: 100,
        pan: 0.0,
        slide: false,
    }
}

fn snapshot(p: &Project) -> Snapshot {
    Snapshot::new(p.clone(), Vec::new())
}

fn engine(p: &Project) -> (Engine, EngineHandle) {
    let (engine, mut handle) = Engine::new(RATE, Arc::new(Shared::new()));
    let set = Command::SetSnapshot(Box::new(snapshot(p)));
    handle.commands.push(set).ok().unwrap();
    (engine, handle)
}

/// Runs for `steps` steps; when each new note began, and its pitch.
fn notes_started(engine: &mut Engine, steps: usize) -> Vec<(usize, u8)> {
    let mut found = Vec::new();
    let mut last = engine.age;
    let mut out = [0.0; BLOCK * 2];
    for block in 0..steps * STEP / BLOCK {
        engine.process(&mut out);
        for voice in engine.voices.iter().filter(|v| v.active && v.age > last) {
            found.push((block * BLOCK + voice.began() as usize, voice.pitch));
        }
        last = engine.age;
    }
    found
}

#[test]
fn a_chord_in_a_pattern_plays_as_a_run_and_stays_written_as_a_chord() {
    let mut p = project();
    *p.patterns[0].notes_mut(0) = vec![note(60), note(64), note(67)];
    let snap = snapshot(&p);
    let run: Vec<u8> = snap.project.patterns[0]
        .notes(0)
        .iter()
        .map(|n| n.pitch)
        .collect();
    assert_eq!(run.len(), 16);
    assert_eq!(run[..4], [60, 64, 67, 60]);
    // Taking the project back out does not spread it a second time.
    let again = snap.project().clone();
    let snap = snap.with_project(again);
    assert_eq!(snap.project.patterns[0].notes(0).len(), 16);
    assert!(snap.arps[0].is_some());
    p.channels[0].arp.on = false;
    assert_eq!(snapshot(&p).project.patterns[0].notes(0).len(), 3);
}

#[test]
fn held_keys_run_in_time_until_let_go() {
    let (mut engine, mut handle) = engine(&project());
    for pitch in [67, 60, 64] {
        handle.midi.push([0x90, pitch, 100]).unwrap();
    }
    let found = notes_started(&mut engine, 4);
    let pitches: Vec<u8> = found.iter().map(|(_, p)| *p).collect();
    assert_eq!(pitches, [60, 64, 67, 60]);
    for (index, (at, _)) in found.iter().enumerate() {
        assert!(at.abs_diff(index * STEP) < 200, "note {index} at {at}");
    }
    handle.midi.push([0x80, 64, 0]).unwrap();
    let pitches: Vec<u8> = notes_started(&mut engine, 4).iter().map(|n| n.1).collect();
    assert!(pitches.iter().all(|p| [60, 67].contains(p)), "{pitches:?}");
    for pitch in [60, 67] {
        handle.midi.push([0x80, pitch, 0]).unwrap();
    }
    assert_eq!(notes_started(&mut engine, 4), []);
    assert!(engine.voices.iter().all(|v| !v.active || v.released));
}

#[test]
fn held_keys_land_on_the_beat_of_what_is_playing() {
    let (mut engine, mut handle) = engine(&project());
    handle.commands.push(Command::Play).ok().unwrap();
    // A third of the way into a step.
    let mut out = vec![0.0; STEP / 3 / BLOCK * BLOCK * 2];
    engine.process(&mut out);
    let passed = out.len() / 2;
    handle.midi.push([0x90, 60, 100]).unwrap();
    let found = notes_started(&mut engine, 3);
    assert_eq!(found.len(), 3);
    for (index, (at, _)) in found.iter().enumerate() {
        let due = (index + 1) * STEP - passed;
        assert!(at.abs_diff(due) < 200, "note {index} at {at}, not {due}");
    }
}

#[test]
fn more_keys_than_it_holds_and_switching_off_are_harmless() {
    let mut p = project();
    p.channels[0].arp = Arp {
        on: true,
        octaves: 4,
        ..Arp::default()
    };
    let (mut engine, mut handle) = engine(&p);
    for pitch in 40..70 {
        handle.midi.push([0x90, pitch, 100]).unwrap();
    }
    assert!(!notes_started(&mut engine, 4).is_empty());
    p.channels[0].arp.on = false;
    let set = Command::SetSnapshot(Box::new(snapshot(&p)));
    handle.commands.push(set).ok().unwrap();
    assert_eq!(notes_started(&mut engine, 4), []);
}
