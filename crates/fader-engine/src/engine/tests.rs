//! Tests for the engine: sequencing, voices, routing and automation.

use super::*;
use fader_core::{Channel, Clip, Note, TICKS_PER_STEP};

const RATE: u32 = 48_000;

fn engine_with(project: Project, samples: Vec<Option<Arc<Sample>>>) -> (Engine, EngineHandle) {
    let (mut engine, mut handle) = Engine::new(RATE, Arc::new(Shared::new()));
    handle
        .commands
        .push(Command::SetSnapshot(Box::new(Snapshot::new(
            project, samples,
        ))))
        .ok()
        .unwrap();
    engine.process(&mut [0.0; 2]);
    (engine, handle)
}

fn click_sample() -> Arc<Sample> {
    Arc::new(Sample {
        data: vec![1.0; 200],
        rate: RATE,
        stretch: 1.0,
    })
}

fn peak(buf: &[f32]) -> f32 {
    buf.iter().fold(0.0, |m, s| m.max(s.abs()))
}

fn first_sound(buf: &[f32]) -> Option<usize> {
    buf.chunks_exact(2).position(|f| f[0].abs() > 1e-4)
}

/// A new project without the master limiter, whose look-ahead would
/// delay every sound by a millisecond and a half.
fn unlimited() -> Project {
    let mut p = Project::new();
    p.mixer[0].fx.limiter.on = false;
    p
}

/// 120 bpm so one step is 6000 frames at 48 kHz.
fn drum_project(steps: &[u32]) -> Project {
    let mut p = unlimited();
    p.bpm = 120.0;
    p.add_channel(Channel::sampler("Click", None));
    for &step in steps {
        p.toggle_step(0, 0, step);
    }
    p
}

#[test]
fn empty_project_renders_silence() {
    let out = render_offline(Snapshot::new(Project::new(), vec![]), RATE, false, 0, 0.1);
    assert_eq!(peak(&out), 0.0);
}

#[test]
fn sampler_step_sounds_at_its_exact_frame() {
    let snap = Snapshot::new(drum_project(&[2]), vec![Some(click_sample())]);
    let out = render_offline(snap, RATE, false, 0, 0.0);
    assert_eq!(first_sound(&out), Some(12_000));
}

#[test]
fn stopped_engine_does_not_sequence() {
    let (mut engine, _handle) = engine_with(drum_project(&[0]), vec![Some(click_sample())]);
    let mut out = vec![0.0; 4096];
    engine.process(&mut out);
    assert_eq!(peak(&out), 0.0);
}

#[test]
fn pattern_loops_and_retriggers() {
    let (mut engine, mut handle) = engine_with(drum_project(&[0]), vec![Some(click_sample())]);
    handle.commands.push(Command::Play).ok().unwrap();
    let bar = 96_000;
    let mut out = vec![0.0; bar * 2 * 2];
    engine.process(&mut out);
    assert_eq!(first_sound(&out[..bar * 2]), Some(0));
    let second = first_sound(&out[bar * 2..]).expect("no retrigger on the second pass");
    assert!(second <= 1, "second pass started at frame {second}");
}

#[test]
fn muted_channel_is_silent() {
    let mut project = drum_project(&[0]);
    project.channels[0].mute = true;
    let out = render_offline(
        Snapshot::new(project, vec![Some(click_sample())]),
        RATE,
        false,
        0,
        0.0,
    );
    assert_eq!(peak(&out), 0.0);
}

#[test]
fn song_mode_plays_clips_at_their_bar() {
    let mut project = drum_project(&[0]);
    project.clips.push(Clip {
        pattern: 0,
        track: 0,
        bar: 1,
    });
    let out = render_offline(
        Snapshot::new(project, vec![Some(click_sample())]),
        RATE,
        true,
        0,
        0.0,
    );
    assert_eq!(first_sound(&out), Some(96_000));
}

#[test]
fn synth_note_sounds_then_releases_to_silence() {
    let mut project = Project::new();
    project.bpm = 120.0;
    project.add_channel(Channel::synth("Lead"));
    project.patterns[0].notes_mut(0).push(Note {
        start: 0,
        len: TICKS_PER_STEP,
        pitch: 60,
        vel: 100,
        pan: 0.0,
        slide: false,
    });
    let out = render_offline(Snapshot::new(project, vec![]), RATE, false, 0, 3.0);
    assert!(peak(&out[..12_000]) > 0.01);
    assert!(peak(&out[out.len() - 2000..]) < 1e-3);
    assert!(out.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
}

#[test]
fn live_note_holds_until_note_off() {
    let mut project = Project::new();
    project.add_channel(Channel::synth("Lead"));
    let (mut engine, mut handle) = engine_with(project, vec![]);
    handle
        .commands
        .push(Command::NoteOn {
            channel: 0,
            pitch: 64,
            vel: 110,
        })
        .ok()
        .unwrap();
    let mut out = vec![0.0; 48_000];
    engine.process(&mut out);
    assert!(peak(&out[40_000..]) > 0.01, "note should still be held");
    handle
        .commands
        .push(Command::NoteOff { pitch: 64 })
        .ok()
        .unwrap();
    let mut out = vec![0.0; 96_000 * 2];
    engine.process(&mut out);
    assert!(
        peak(&out[out.len() - 2000..]) < 1e-3,
        "note should have released"
    );
}

#[test]
fn midi_keys_play_the_selected_channel_and_drum_pads_play_by_position() {
    let mut project = Project::new();
    project.add_channel(Channel::synth("A"));
    project.add_channel(Channel::synth("B"));
    let (engine, _handle) = engine_with(project, vec![]);
    engine.shared.selected_channel.store(1, Ordering::Relaxed);
    assert_eq!(engine.midi_target(0, 72), (1, 72));
    assert_eq!(engine.midi_target(DRUM_MIDI_CHANNEL, 36), (0, ROOT_NOTE));
    assert_eq!(engine.midi_target(DRUM_MIDI_CHANNEL, 37), (1, ROOT_NOTE));
    assert_eq!(engine.midi_target(DRUM_MIDI_CHANNEL, 60), (1, 60));
}

#[test]
fn raw_midi_note_on_and_off_make_and_end_sound() {
    let mut project = Project::new();
    project.add_channel(Channel::synth("Lead"));
    let (mut engine, mut handle) = engine_with(project, vec![]);
    handle.midi.push([0x90, 60, 100]).unwrap();
    let mut out = vec![0.0; 9600];
    engine.process(&mut out);
    assert!(peak(&out) > 0.01);
    handle.midi.push([0x80, 60, 0]).unwrap();
    let mut out = vec![0.0; 96_000 * 2];
    engine.process(&mut out);
    assert!(peak(&out[out.len() - 2000..]) < 1e-3);
}

#[test]
fn replaced_snapshot_comes_back_as_garbage() {
    let (mut engine, mut handle) = engine_with(Project::new(), vec![]);
    while handle.garbage.pop().is_ok() {}
    handle
        .commands
        .push(Command::SetSnapshot(Box::new(Snapshot::new(
            Project::new(),
            vec![],
        ))))
        .ok()
        .unwrap();
    engine.process(&mut [0.0; 2]);
    assert!(matches!(handle.garbage.pop(), Ok(Garbage::Snapshot(_))));
}

#[test]
fn preview_plays_and_finishes() {
    let (mut engine, mut handle) = engine_with(unlimited(), vec![]);
    handle
        .commands
        .push(Command::Preview(click_sample()))
        .ok()
        .unwrap();
    let mut out = vec![0.0; 2000];
    engine.process(&mut out);
    assert!(peak(&out[..100]) > 0.1);
    assert_eq!(peak(&out[1000..]), 0.0);
    assert!(engine.preview.is_none());
}

#[test]
fn voice_stealing_never_exceeds_the_pool() {
    let mut project = Project::new();
    project.add_channel(Channel::synth("Lead"));
    let (mut engine, mut handle) = engine_with(project, vec![]);
    for pitch in 0..100u8 {
        handle
            .commands
            .push(Command::NoteOn {
                channel: 0,
                pitch,
                vel: 100,
            })
            .ok()
            .unwrap();
    }
    engine.process(&mut [0.0; 256]);
    assert_eq!(
        engine.voices.iter().filter(|v| v.active).count(),
        MAX_VOICES
    );
}

#[test]
fn soft_clip_is_transparent_when_quiet_and_bounded_when_loud() {
    assert_eq!(soft_clip(0.5), 0.5);
    assert!(soft_clip(10.0) <= 1.0);
    assert!(soft_clip(-10.0) >= -1.0);
}

fn render_peak(project: Project) -> f32 {
    let snap = Snapshot::new(project, vec![Some(click_sample())]);
    peak(&render_offline(snap, RATE, false, 0, 0.0))
}

#[test]
fn a_track_routed_into_another_is_heard_through_it() {
    let mut project = drum_project(&[0]);
    project.channels[0].mixer_track = 1;
    assert!(project.route_track(1, 2));
    assert!(render_peak(project.clone()) > 0.1);
    project.mixer[2].mute = true;
    assert_eq!(render_peak(project), 0.0);
}

#[test]
fn routing_works_whichever_track_comes_first() {
    let mut project = drum_project(&[0]);
    project.channels[0].mixer_track = 6;
    assert!(project.route_track(6, 3));
    assert!(project.route_track(3, 8));
    assert!(render_peak(project.clone()) > 0.1);
    project.mixer[8].mute = true;
    assert_eq!(render_peak(project), 0.0);
}

#[test]
fn the_hundredth_insert_sounds() {
    let mut project = drum_project(&[0]);
    while project.add_mixer_track().is_some() {}
    project.channels[0].mixer_track = MAX_MIXER_TRACKS - 1;
    assert!(render_peak(project) > 0.1);
}

#[test]
fn a_new_track_plays_to_the_master_until_its_effects_arrive() {
    let mut project = drum_project(&[0]);
    let track = project.add_mixer_track().unwrap();
    project.channels[0].mixer_track = track;
    let (mut engine, mut handle) = engine_with(project, vec![Some(click_sample())]);
    handle.commands.push(Command::Play).ok().unwrap();
    let mut out = vec![0.0; 1024];
    engine.process(&mut out);
    assert!(peak(&out) > 0.1);
    let fx = Box::new(FxState::new(handle.rate));
    handle.commands.push(Command::AddFx(fx)).ok().unwrap();
    engine.process(&mut out);
    assert_eq!(engine.fx.len(), MIXER_TRACKS + 1);
}

#[test]
fn pitch_and_modulation_wheels_are_read_from_midi() {
    let (mut engine, mut handle) = engine_with(Project::new(), vec![]);
    handle.midi.push([0xE0, 0x7F, 0x7F]).unwrap();
    handle.midi.push([0xB0, MIDI_MOD_WHEEL, 127]).unwrap();
    engine.process(&mut [0.0; 2]);
    assert!((engine.bend - BEND_RANGE).abs() < 0.01);
    assert_eq!(engine.modulation, 1.0);
    handle.midi.push([0xE0, 0x00, 0x40]).unwrap();
    engine.process(&mut [0.0; 2]);
    assert_eq!(engine.bend, 0.0);
}

#[test]
fn pitch_wheel_bends_a_held_note_but_not_the_sequence() {
    let mut project = Project::new();
    project.add_channel(Channel::synth("Synth"));
    let crossings = |bend: Option<[u8; 3]>| {
        let (mut engine, mut handle) = engine_with(project.clone(), vec![]);
        if let Some(bend) = bend {
            handle.midi.push(bend).unwrap();
        }
        handle.midi.push([0x90, 69, 100]).unwrap();
        let mut out = vec![0.0; RATE as usize];
        engine.process(&mut out);
        out.chunks_exact(2)
            .zip(out.chunks_exact(2).skip(1))
            .filter(|(a, b)| a[0] <= 0.0 && b[0] > 0.0)
            .count()
    };
    let plain = crossings(None);
    let bent = crossings(Some([0xE0, 0x7F, 0x7F]));
    assert!(bent > plain, "bent {bent} crossings, plain {plain}");
}

#[test]
fn automation_moves_a_control_as_the_song_plays() {
    use fader_core::{AutoPoint, AutoTarget, AutomationClip};
    let mut project = drum_project(&[0, 8]);
    project.clips.push(Clip {
        pattern: 0,
        track: 0,
        bar: 0,
    });
    let silence = |tick| AutoPoint { tick, value: 0.0 };
    project.automation.push(AutomationClip {
        target: AutoTarget::ChannelVolume(0),
        track: 1,
        bar: 0,
        bars: 1,
        points: vec![
            AutoPoint {
                tick: 0,
                value: 0.8,
            },
            silence(4 * TICKS_PER_STEP),
        ],
    });
    let snapshot = |project: &Project| Snapshot::new(project.clone(), vec![Some(click_sample())]);
    let song = render_offline(snapshot(&project), RATE, true, 0, 0.0);
    let half = song.len() / 2;
    assert!(
        peak(&song[..half]) > 0.1,
        "the first hit plays at full volume"
    );
    assert_eq!(peak(&song[half..]), 0.0, "the second is faded out");
    let pattern = render_offline(snapshot(&project), RATE, false, 0, 0.0);
    assert!(
        peak(&pattern[half..]) > 0.1,
        "pattern mode ignores the song's curves"
    );
}

#[test]
fn automated_controls_go_back_to_their_setting_when_the_song_stops() {
    use fader_core::{AutoPoint, AutoTarget, AutomationClip};
    let mut project = drum_project(&[0]);
    project.clips.push(Clip {
        pattern: 0,
        track: 0,
        bar: 0,
    });
    project.automation.push(AutomationClip {
        target: AutoTarget::ChannelVolume(0),
        track: 1,
        bar: 0,
        bars: 1,
        points: vec![AutoPoint {
            tick: 0,
            value: 0.0,
        }],
    });
    let (mut engine, mut handle) = engine_with(project, vec![Some(click_sample())]);
    let mut send = |command| handle.commands.push(command).ok().unwrap();
    send(Command::SetSongMode(true));
    send(Command::Play);
    let mut out = vec![0.0; 4_800];
    engine.process(&mut out);
    assert_eq!(peak(&out), 0.0, "the curve holds the channel silent");
    send(Command::Stop);
    send(Command::SetSongMode(false));
    send(Command::Seek(0));
    send(Command::Play);
    let mut out = vec![0.0; 4_800];
    engine.process(&mut out);
    assert!(
        peak(&out) > 0.1,
        "the pattern plays at the channel's own volume"
    );
}

#[test]
fn a_slide_note_bends_the_playing_note_instead_of_starting_one() {
    let mut project = Project::new();
    project.add_channel(Channel::synth("Lead"));
    let note = |start: u32, pitch: u8, slide: bool| Note {
        start: start * TICKS_PER_STEP,
        len: 8 * TICKS_PER_STEP,
        pitch,
        vel: 100,
        pan: 0.0,
        slide,
    };
    *project.patterns[0].notes_mut(0) = vec![note(0, 60, false), note(2, 67, true)];
    let (mut engine, mut handle) = engine_with(project, vec![]);
    handle.commands.push(Command::Play).ok().unwrap();
    let mut out = vec![0.0; 48_000];
    engine.process(&mut out);
    assert_eq!(engine.voices.iter().filter(|v| v.active).count(), 1);
    assert!(peak(&out) > 0.01);
}

#[test]
fn a_note_panned_hard_left_is_silent_on_the_right() {
    let mut project = drum_project(&[0]);
    project.patterns[0].notes_mut(0)[0].pan = -1.0;
    let out = render_offline(
        Snapshot::new(project, vec![Some(click_sample())]),
        RATE,
        false,
        0,
        0.0,
    );
    let side = |offset: usize| {
        peak(
            &out.iter()
                .skip(offset)
                .step_by(2)
                .copied()
                .collect::<Vec<_>>(),
        )
    };
    assert!(side(0) > 0.1);
    assert!(side(1) < 1e-4, "right side gave {}", side(1));
}

#[test]
fn a_slide_moves_a_chord_together() {
    let mut project = Project::new();
    project.add_channel(Channel::synth("Lead"));
    let note = |pitch: u8, slide: bool| Note {
        start: 0,
        len: 8 * TICKS_PER_STEP,
        pitch,
        vel: 100,
        pan: 0.0,
        slide,
    };
    *project.patterns[0].notes_mut(0) = vec![note(60, false), note(64, false), note(66, true)];
    let (mut engine, mut handle) = engine_with(project, vec![]);
    handle.commands.push(Command::Play).ok().unwrap();
    let mut out = vec![0.0; 9_600];
    engine.process(&mut out);
    let sounding: Vec<&Voice> = engine.voices.iter().filter(|v| v.active).collect();
    assert_eq!(sounding.len(), 2);
    // The newest note (64) heads for 66; the other moves the same two semitones.
    assert!(sounding.iter().all(|v| v.slide_target() == 2.0));
}

/// Two click channels. Pattern 0 has a hit on both, pattern 1 only on the
/// second.
fn live_engine() -> (Engine, EngineHandle) {
    let mut project = drum_project(&[0]);
    project.add_channel(Channel::sampler("Click 2", None));
    project.toggle_step(0, 1, 0);
    let second = project.add_pattern();
    project.toggle_step(second, 1, 0);
    let samples = vec![Some(click_sample()), Some(click_sample())];
    let (engine, mut handle) = engine_with(project, samples);
    handle.commands.push(Command::SetLive(true)).ok().unwrap();
    (engine, handle)
}

/// Frames in one bar at 120 bpm, as interleaved stereo samples.
const BAR: usize = RATE as usize * 2;

fn launch(deck: usize, pattern: Option<usize>) -> Command {
    Command::Launch {
        deck,
        pattern,
        one_shot: false,
    }
}

fn launch_once(deck: usize, pattern: usize) -> Command {
    Command::Launch {
        deck,
        pattern: Some(pattern),
        one_shot: true,
    }
}

/// The channels of the notes a deck is sounding.
fn deck_channels(engine: &Engine, deck: u8) -> Vec<usize> {
    let mut channels: Vec<usize> = engine
        .voices
        .iter()
        .filter(|v| v.active && v.deck == Some(deck))
        .map(|v| v.channel)
        .collect();
    channels.sort_unstable();
    channels
}

#[test]
fn a_deck_plays_every_channel_of_its_pattern_at_once_when_stopped() {
    let (mut engine, mut handle) = live_engine();
    handle.commands.push(launch(0, Some(0))).ok().unwrap();
    // Short enough that the clicks are still sounding.
    let mut out = vec![0.0; 128];
    engine.process(&mut out);
    assert!(engine.playing);
    assert!(peak(&out) > 0.1);
    assert_eq!(engine.shared.live.playing(0), Some(0));
    assert_eq!(engine.shared.live.playing(1), None);
    assert_eq!(deck_channels(&engine, 0), vec![0, 1]);
}

#[test]
fn both_decks_can_play_the_same_channel_together() {
    let (mut engine, mut handle) = live_engine();
    handle.commands.push(launch(0, Some(0))).ok().unwrap();
    handle.commands.push(launch(1, Some(1))).ok().unwrap();
    engine.process(&mut vec![0.0; 128]);
    assert_eq!(deck_channels(&engine, 0), vec![0, 1]);
    assert_eq!(deck_channels(&engine, 1), vec![1]);
}

#[test]
fn a_launch_while_playing_waits_for_the_next_bar() {
    let (mut engine, mut handle) = live_engine();
    handle.commands.push(launch(0, Some(0))).ok().unwrap();
    engine.process(&mut vec![0.0; BAR]);
    handle.commands.push(launch(0, Some(1))).ok().unwrap();
    engine.process(&mut vec![0.0; BAR / 2]);
    assert_eq!(engine.shared.live.playing(0), Some(0));
    assert_eq!(engine.shared.live.queued(0), Queued::Play(1));
    // The bar line is at the end of the first bar.
    engine.process(&mut vec![0.0; BAR]);
    assert_eq!(engine.shared.live.playing(0), Some(1));
    assert_eq!(engine.shared.live.queued(0), Queued::Nothing);
}

#[test]
fn a_launch_waits_only_for_the_next_beat_when_the_grid_is_a_beat() {
    let (mut engine, mut handle) = live_engine();
    handle
        .commands
        .push(Command::SetLaunchGrid(fader_core::PPQ))
        .ok()
        .unwrap();
    handle.commands.push(launch(0, Some(0))).ok().unwrap();
    // A little past the first beat line.
    engine.process(&mut vec![0.0; BAR / 2 + 200]);
    handle.commands.push(launch(1, Some(1))).ok().unwrap();
    engine.process(&mut vec![0.0; BAR / 2]);
    assert_eq!(
        engine.shared.live.playing(1),
        Some(1),
        "started on the beat"
    );
}

#[test]
fn a_deck_pattern_loops_on_its_own_length() {
    let (mut engine, mut handle) = live_engine();
    handle.commands.push(launch(0, Some(0))).ok().unwrap();
    let mut out = vec![0.0; BAR * 6];
    engine.process(&mut out);
    // A hit at the start of each one-bar loop.
    for bar in 0..3 {
        let at = bar * BAR * 2;
        assert!(peak(&out[at..at + 2_000]) > 0.1, "bar {bar}");
    }
}

#[test]
fn stopping_a_deck_leaves_the_other_playing() {
    let (mut engine, mut handle) = live_engine();
    handle.commands.push(launch(0, Some(0))).ok().unwrap();
    handle.commands.push(launch(1, Some(1))).ok().unwrap();
    engine.process(&mut vec![0.0; 2_000]);
    handle.commands.push(launch(0, None)).ok().unwrap();
    engine.process(&mut vec![0.0; BAR * 2]);
    assert_eq!(engine.shared.live.playing(0), None);
    assert_eq!(engine.shared.live.playing(1), Some(1));
}

#[test]
fn a_launch_of_a_pattern_that_is_not_there_is_ignored() {
    let (mut engine, mut handle) = live_engine();
    handle.commands.push(launch(0, Some(40))).ok().unwrap();
    engine.process(&mut vec![0.0; 2_000]);
    assert!(!engine.playing);
    assert_eq!(engine.shared.live.playing(0), None);
}

#[test]
fn a_deck_with_no_gain_is_silent_and_the_other_deck_is_not() {
    let (mut engine, mut handle) = live_engine();
    let quiet = DeckMix {
        gain: 0.0,
        ..DeckMix::default()
    };
    let mix = |deck| Command::SetDeckMix { deck, mix: quiet };
    handle.commands.push(mix(0)).ok().unwrap();
    handle.commands.push(launch(0, Some(0))).ok().unwrap();
    let mut out = vec![0.0; 2_000];
    engine.process(&mut out);
    assert!(peak(&out) < 1e-6, "deck A faded out");
    handle.commands.push(launch(1, Some(1))).ok().unwrap();
    // Deck B starts on the next bar.
    let mut out = vec![0.0; BAR * 2 + 2_000];
    engine.process(&mut out);
    assert!(peak(&out[BAR * 2 - 2_000..]) > 0.1, "deck B plays");
}

#[test]
fn a_deck_send_keeps_sounding_after_its_notes() {
    let (mut engine, mut handle) = live_engine();
    let wet = DeckMix {
        reverb: 1.0,
        ..DeckMix::default()
    };
    handle
        .commands
        .push(Command::SetDeckMix { deck: 0, mix: wet })
        .ok()
        .unwrap();
    handle.commands.push(launch(0, Some(0))).ok().unwrap();
    engine.process(&mut vec![0.0; 2_000]);
    handle.commands.push(Command::Stop).ok().unwrap();
    // The click is long gone; the reverb tail is not.
    let mut out = vec![0.0; 4_000];
    engine.process(&mut out);
    assert!(peak(&out) > 1e-4, "reverb tail");
}

#[test]
fn a_one_shot_plays_once_then_the_deck_returns_to_its_loop() {
    let (mut engine, mut handle) = live_engine();
    handle.commands.push(launch(0, Some(0))).ok().unwrap();
    engine.process(&mut vec![0.0; BAR / 2]);
    handle.commands.push(launch_once(0, 1)).ok().unwrap();
    // Waits for the bar line like any launch.
    engine.process(&mut vec![0.0; BAR * 2]);
    assert_eq!(engine.shared.live.playing(0), Some(1), "the one-shot plays");
    // Pattern 1 is one bar long; after it the loop comes back on its own.
    engine.process(&mut vec![0.0; BAR * 2]);
    assert_eq!(engine.shared.live.playing(0), Some(0), "back to the loop");
}

#[test]
fn a_one_shot_on_a_stopped_deck_stops_when_it_ends() {
    let (mut engine, mut handle) = live_engine();
    handle.commands.push(launch_once(0, 1)).ok().unwrap();
    engine.process(&mut vec![0.0; 128]);
    assert_eq!(engine.shared.live.playing(0), Some(1));
    engine.process(&mut vec![0.0; BAR * 2]);
    assert_eq!(engine.shared.live.playing(0), None, "nothing to return to");
}

#[test]
fn the_loop_comes_back_in_time_with_its_first_beat_on_the_bar() {
    let (mut engine, mut handle) = live_engine();
    handle.commands.push(launch(0, Some(0))).ok().unwrap();
    engine.process(&mut vec![0.0; BAR / 2]);
    handle.commands.push(launch_once(0, 1)).ok().unwrap();
    // To the bar line, through the one-bar one-shot, to just past the next.
    engine.process(&mut vec![0.0; BAR * 3 / 2 + BAR * 2 - 2_000]);
    let mut out = vec![0.0; 4_000];
    engine.process(&mut out);
    assert!(
        peak(&out[2_000..]) > 0.1,
        "pattern 0's hit lands on the bar"
    );
}
