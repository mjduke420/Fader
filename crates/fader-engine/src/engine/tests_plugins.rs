use super::*;
use fader_core::{Channel, Note, TICKS_PER_STEP};
use std::sync::Mutex;

/// Remembers what it was told, and plays a steady 0.5 while a key is down.
struct Fake {
    log: Arc<Mutex<Vec<(u64, PluginEventKind)>>>,
    down: i32,
    clock: u64,
}

impl PluginNode for Fake {
    fn process(&mut self, _bpm: f32, events: &[PluginEvent], out: &mut [f32]) {
        let mut log = self.log.lock().unwrap();
        let mut last = 0;
        for event in events {
            assert!(event.at >= last, "events come in time order");
            assert!((event.at as usize) < out.len() / 2, "and inside the block");
            last = event.at;
            log.push((self.clock + u64::from(event.at), event.kind));
            match event.kind {
                PluginEventKind::NoteOn { .. } => self.down += 1,
                PluginEventKind::NoteOff { .. } => self.down -= 1,
                PluginEventKind::Midi(_) => {}
            }
        }
        out.fill(if self.down > 0 { 0.5 } else { 0.0 });
        self.clock += out.len() as u64 / 2;
    }

    fn into_any(self: Box<Self>) -> Box<dyn std::any::Any> {
        self
    }
}

type Log = Arc<Mutex<Vec<(u64, PluginEventKind)>>>;

fn fake() -> (Box<dyn PluginNode>, Log) {
    let log = Log::default();
    let node = Fake {
        log: log.clone(),
        down: 0,
        clock: 0,
    };
    (Box::new(node), log)
}

fn note(step: u32, steps: u32, pitch: u8) -> Note {
    Note {
        start: step * TICKS_PER_STEP,
        len: steps * TICKS_PER_STEP,
        pitch,
        vel: 127,
        pan: 0.0,
        slide: false,
    }
}

/// An engine with one plugin channel holding `notes`.
fn plugged(notes: Vec<Note>) -> (Engine, EngineHandle, Log) {
    let mut project = Project::new();
    project.add_channel(Channel::plugin("Lead", "test", "Test"));
    *project.patterns[0].notes_mut(0) = notes;
    let (mut engine, mut handle) = Engine::new(48_000, Arc::new(Shared::new()));
    let snap = Snapshot::new(project, vec![None]);
    handle
        .commands
        .push(Command::SetSnapshot(Box::new(snap)))
        .ok();
    let (node, log) = fake();
    handle.commands.push(Command::add_plugin(1, node)).ok();
    engine.process(&mut [0.0; 128]);
    (engine, handle, log)
}

fn run(engine: &mut Engine, frames: usize) -> Vec<f32> {
    let mut out = vec![0.0; frames * 2];
    engine.process(&mut out);
    out
}

fn ons_and_offs(log: &Log) -> (usize, usize) {
    let log = log.lock().unwrap();
    let on = |k: &PluginEventKind| matches!(k, PluginEventKind::NoteOn { .. });
    let off = |k: &PluginEventKind| matches!(k, PluginEventKind::NoteOff { .. });
    (
        log.iter().filter(|(_, k)| on(k)).count(),
        log.iter().filter(|(_, k)| off(k)).count(),
    )
}

#[test]
fn the_sequence_reaches_the_plugin_on_the_exact_frame() {
    let (mut engine, mut handle, log) = plugged(vec![note(0, 2, 60), note(4, 1, 64)]);
    handle.commands.push(Command::Play).ok();
    let out = run(&mut engine, 48_000);
    // One block went by before Play.
    let step = 60.0 / f64::from(engine.snap.project.bpm) / 4.0 * 48_000.0;
    let at = |steps: f64| 64.0 + steps * step;
    let log = log.lock().unwrap();
    let expected = [
        (at(0.0), 60, true),
        (at(2.0), 60, false),
        (at(4.0), 64, true),
        (at(5.0), 64, false),
    ];
    assert_eq!(log.len(), 4, "{log:?}");
    for ((time, kind), (when, key, on)) in log.iter().zip(expected) {
        assert!((*time as f64 - when).abs() <= 1.5, "{time} for {when}");
        match kind {
            PluginEventKind::NoteOn { key: k, velocity } => {
                assert!(on && *k == key && (*velocity - 1.0).abs() < 1e-3)
            }
            PluginEventKind::NoteOff { key: k } => assert!(!on && *k == key),
            PluginEventKind::Midi(_) => panic!(),
        }
    }
    assert!(out[1000] > 0.1, "and is heard");
}

#[test]
fn volume_mute_and_the_mixer_track_apply_to_a_plugin() {
    let (mut engine, mut handle, _log) = plugged(vec![]);
    handle
        .commands
        .push(Command::NoteOn {
            channel: 0,
            pitch: 60,
            vel: 100,
        })
        .ok();
    assert!(run(&mut engine, 512)[1000] > 0.1);
    let mut project = engine.snap.project.clone();
    project.channels[0].mute = true;
    let snap = Snapshot::new(project, vec![None]);
    handle
        .commands
        .push(Command::SetSnapshot(Box::new(snap)))
        .ok();
    assert_eq!(run(&mut engine, 512)[1000], 0.0);
}

#[test]
fn a_quick_tap_still_sounds_and_lets_go() {
    let (mut engine, mut handle, log) = plugged(vec![]);
    handle.midi.push([0x90, 60, 100]).ok();
    handle.midi.push([0x80, 60, 0]).ok();
    let out = run(&mut engine, 256);
    assert!(out.iter().any(|x| *x > 0.1));
    assert_eq!(ons_and_offs(&log), (1, 1));
}

#[test]
fn restriking_a_key_ends_it_once_for_each_start() {
    // The second C starts while the first is still held.
    let (mut engine, mut handle, log) = plugged(vec![note(0, 4, 60), note(2, 4, 60)]);
    handle.commands.push(Command::Play).ok();
    let out = run(&mut engine, 48_000);
    assert_eq!(ons_and_offs(&log), (2, 2));
    let step = (60.0 / engine.snap.project.bpm / 4.0 * 48_000.0) as usize;
    assert!(
        out[step * 5 * 2] > 0.1,
        "the second note outlives the first"
    );
    assert_eq!(out[step * 7 * 2], 0.0, "and ends on time");
}

#[test]
fn no_note_hangs_when_voices_are_stolen_or_the_music_stops() {
    let (mut engine, mut handle, log) = plugged(vec![]);
    // More keys than there are voices, then all but the stolen let go.
    for key in 0..100u8 {
        handle.midi.push([0x90, key, 100]).ok();
    }
    run(&mut engine, 256);
    for key in 0..100u8 {
        handle.midi.push([0x80, key, 0]).ok();
    }
    run(&mut engine, 256);
    let (on, off) = ons_and_offs(&log);
    assert_eq!(on, off);
    assert!(on >= MAX_VOICES);

    let (mut engine, mut handle, log) = plugged(vec![note(0, 16, 60)]);
    handle.commands.push(Command::Play).ok();
    run(&mut engine, 1024);
    handle.commands.push(Command::Stop).ok();
    run(&mut engine, 1024);
    assert_eq!(ons_and_offs(&log), (1, 1));
}

#[test]
fn wheels_go_to_the_selected_plugin() {
    let (mut engine, mut handle, log) = plugged(vec![]);
    handle.midi.push([0xE3, 0, 96]).ok();
    run(&mut engine, 64);
    let log = log.lock().unwrap();
    assert_eq!(log.last().unwrap().1, PluginEventKind::Midi([0xE0, 0, 96]));
}

#[test]
fn an_unplugged_plugin_comes_back_to_be_shut_down() {
    let (mut engine, mut handle, _log) = plugged(vec![]);
    while handle.garbage.pop().is_ok() {}
    handle.commands.push(Command::RemovePlugin(1)).ok();
    run(&mut engine, 64);
    let Ok(Garbage::Plugin(slot)) = handle.garbage.pop() else {
        panic!("nothing came back");
    };
    assert_eq!(slot.uid(), 1);
    assert!(slot.into_node().into_any().downcast::<Fake>().is_ok());
}

#[test]
fn a_deck_mixes_the_plugin_it_plays() {
    let (mut engine, mut handle, _log) = plugged(vec![note(0, 16, 60)]);
    let mix = DeckMix {
        gain: 0.0,
        ..DeckMix::default()
    };
    for command in [
        Command::SetLive(true),
        Command::SetDeckMix { deck: 0, mix },
        Command::Launch {
            deck: 0,
            pattern: Some(0),
            one_shot: false,
        },
    ] {
        handle.commands.push(command).ok();
    }
    let silent = run(&mut engine, 4096);
    assert!(silent[4000].abs() < 1e-9);
    let mix = DeckMix::default();
    handle
        .commands
        .push(Command::SetDeckMix { deck: 0, mix })
        .ok();
    assert!(run(&mut engine, 4096)[4000] > 0.1);
}

#[test]
fn offline_rendering_plays_the_plugins_it_is_given() {
    let mut project = Project::new();
    project.add_channel(Channel::plugin("Lead", "test", "Test"));
    *project.patterns[0].notes_mut(0) = vec![note(0, 4, 60)];
    let (node, _log) = fake();
    let slots = vec![Box::new(PluginSlot::new(1, node))];
    let snap = Snapshot::new(project, vec![None]);
    let (audio, back) = render_with_plugins(snap, 48_000, false, 0, 0.1, slots);
    assert!(audio[1000] > 0.1);
    assert_eq!(back.len(), 1);
}
