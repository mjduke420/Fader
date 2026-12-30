//! Tests for singing along: the microphone through the engine, the keyboard
//! playing the vocoder, and takes landing in time.

use super::*;
use crate::singing::test_voice::{sing, Vowel};
use fader_core::{Channel, Clip};

const RATE: u32 = 48_000;
const BAR: usize = 96_000;

/// 120 bpm, so a bar is 96000 frames, with the voice left untouched.
fn plain_project() -> Project {
    let mut p = Project::new();
    p.bpm = 120.0;
    p.mixer[0].fx.limiter.on = false;
    p.voice.tune.on = false;
    p.voice.gate = fader_core::singing::VOICE_GATE_OFF;
    p.voice.level = 1.0;
    p
}

struct Stage {
    engine: Engine,
    handle: EngineHandle,
    mic: Producer<f32>,
    /// Frames of microphone given so far.
    sung: usize,
}

impl Stage {
    fn new(project: Project) -> Self {
        let (engine, handle) = Engine::new(RATE, Arc::new(Shared::new()));
        let (mic, incoming) = RingBuffer::new(RATE as usize);
        let mut stage = Self {
            engine,
            handle,
            mic,
            sung: 0,
        };
        stage.send(Command::SetSnapshot(Box::new(Snapshot::new(
            project,
            vec![],
        ))));
        stage.send(Command::SetMic(Some(Box::new(MicFeed::new(
            incoming, 1, RATE,
        )))));
        stage
    }

    fn send(&mut self, command: Command) {
        assert!(self.handle.commands.push(command).is_ok());
    }

    /// Plays `frames`, singing `voice(frame)` into the microphone meanwhile.
    fn play(&mut self, frames: usize, voice: impl Fn(usize) -> f32) -> Vec<f32> {
        let mut out = vec![0.0; frames * 2];
        for block in out.chunks_mut(256) {
            for _ in 0..block.len() / 2 {
                self.mic.push(voice(self.sung)).unwrap();
                self.sung += 1;
            }
            self.engine.process(block);
        }
        out
    }

    fn take(&mut self) -> Option<Box<VoiceTake>> {
        while let Ok(item) = self.handle.garbage.pop() {
            if let Garbage::Take(take) = item {
                return Some(take);
            }
        }
        None
    }
}

fn peak(buf: &[f32]) -> f32 {
    buf.iter().fold(0.0, |m, s| m.max(s.abs()))
}

fn tone(frame: usize) -> f32 {
    (frame as f32 * 0.05).sin() * 0.3
}

#[test]
fn the_voice_plays_through_its_mixer_track() {
    let mut project = plain_project();
    project.voice.mixer_track = 2;
    project.mixer[2].volume = 1.0;
    project.mixer[0].volume = 1.0;
    let mut stage = Stage::new(project.clone());
    assert!(peak(&stage.play(9_600, tone)[9_600..]) > 0.25);
    assert!(stage.engine.shared.take_peak(2) > 0.25);
    project.mixer[2].mute = true;
    let mut stage = Stage::new(project);
    assert!(peak(&stage.play(9_600, tone)) < 1e-4);
}

#[test]
fn turning_off_monitoring_or_the_microphone_silences_the_voice() {
    let mut stage = Stage::new(plain_project());
    stage.send(Command::SetMonitor(false));
    assert_eq!(peak(&stage.play(9_600, tone)), 0.0);
    stage.send(Command::SetMonitor(true));
    assert!(peak(&stage.play(9_600, tone)) > 0.1);
    stage.send(Command::SetMic(None));
    assert_eq!(peak(&stage.play(9_600, tone)), 0.0);
    let mut returned = false;
    while let Ok(item) = stage.handle.garbage.pop() {
        returned |= matches!(item, Garbage::Mic(_));
    }
    assert!(returned, "the feed goes back to be freed");
}

#[test]
fn keys_play_the_vocoder_while_it_is_on_and_the_channel_while_it_is_off() {
    let mut project = plain_project();
    project.add_channel(Channel::synth("Keys"));
    project.voice.vocoder.on = true;
    let sung = sing(Vowel::Ah, 2.0, RATE as f32, |_| 130.0);
    let voice = |i: usize| sung[i % sung.len()];
    let mut stage = Stage::new(project.clone());
    assert!(peak(&stage.play(9_600, voice)) < 1e-4, "no key, no sound");
    stage.handle.midi.push([0x90, 60, 100]).unwrap();
    assert!(peak(&stage.play(9_600, voice)[9_600..]) > 0.05);
    assert!(stage.engine.voices.iter().all(|v| !v.active));
    stage.handle.midi.push([0x80, 60, 0]).unwrap();
    stage.play(9_600, voice);
    assert!(peak(&stage.play(9_600, voice)) < 1e-4, "let go");
    // A pad on the drum channel still plays its rack channel.
    stage.handle.midi.push([0x99, 36, 100]).unwrap();
    stage.play(256, voice);
    assert!(stage.engine.voices.iter().any(|v| v.active));

    project.voice.vocoder.on = false;
    let mut stage = Stage::new(project);
    stage.handle.midi.push([0x90, 60, 100]).unwrap();
    stage.play(256, voice);
    assert!(stage.engine.voices.iter().any(|v| v.active));
}

/// Sings a click exactly on the beat as the singer hears it: `late` frames
/// after the engine plays it, there and back. Returns where in the take the
/// click on each beat was recorded, relative to that beat.
fn click_errors(project: Project, setup: &[fn() -> Command], late: usize) -> (u32, Vec<i64>) {
    let mut stage = Stage::new(project);
    setup.iter().for_each(|command| stage.send(command()));
    let beat = BAR / 4;
    let click = |i: usize| f32::from(i >= late && (i - late) % beat < 96) * 0.8;
    // Let the feed settle before the music starts, on a whole beat.
    stage.play(BAR, click);
    let delay = late as f32 / RATE as f32;
    let take = VoiceTake::new(1, delay, RATE as f32);
    stage.send(Command::RecordVoice(Box::new(take)));
    let mut found = None;
    for _ in 0..60 {
        stage.play(BAR / 4, click);
        found = found.or_else(|| stage.take());
    }
    let take = found.expect("the take finishes");
    assert!(take.finished);
    assert_eq!(take.audio.len(), BAR);
    let errors = (0..4)
        .map(|b| {
            let from = if b == 0 { 0 } else { -2_000i64 };
            (from..2_000)
                .find(|&i| {
                    let at = (b * beat) as i64 + i;
                    take.audio.get(at as usize).is_some_and(|s| s.abs() > 0.2)
                })
                .unwrap_or_else(|| panic!("no click near beat {b}"))
        })
        .collect();
    (take.start, errors)
}

fn assert_in_time(errors: &[i64]) {
    // 5 ms, less than anyone can hear between a voice and a beat.
    assert!(errors.iter().all(|e| e.abs() < 240), "off by {errors:?}");
}

#[test]
fn a_take_in_pattern_mode_lines_up_with_the_beat() {
    for late in [0, 1_440, 3_360] {
        let (start, errors) = click_errors(plain_project(), &[], late);
        assert_eq!(start % TICKS_PER_BAR, 0, "the top of the pattern");
        assert_in_time(&errors);
    }
}

#[test]
fn a_take_with_the_corrector_on_still_lines_up() {
    let mut project = plain_project();
    project.voice.tune.on = true;
    let (_, errors) = click_errors(project, &[], 1_440);
    assert_in_time(&errors);
}

#[test]
fn a_take_over_the_song_knows_its_bar() {
    let mut project = plain_project();
    project.clips.push(Clip {
        pattern: 0,
        track: 0,
        bar: 3,
    });
    let (start, errors) = click_errors(project, &[|| Command::SetSongMode(true)], 1_440);
    assert_eq!(start, TICKS_PER_BAR, "one bar of lead-in");
    assert_in_time(&errors);
}

#[test]
fn a_live_take_starts_on_the_launch_line() {
    let setup: [fn() -> Command; 2] = [
        || Command::SetLive(true),
        || Command::SetLaunchGrid(TICKS_PER_BAR * 2),
    ];
    let (start, errors) = click_errors(plain_project(), &setup, 1_440);
    assert_eq!(start, TICKS_PER_BAR * 2);
    assert_in_time(&errors);
}

/// A stage with a guitar plugged in: `Stage::play` gives it mono, so the
/// two sides are pushed here.
fn guitar_stage(project: Project) -> Stage {
    let mut stage = Stage::new(project);
    let (mic, incoming) = RingBuffer::new(RATE as usize);
    stage.mic = mic;
    let feed = MicFeed::new(incoming, 2, RATE).in_stereo();
    stage.send(Command::SetMic(Some(Box::new(feed))));
    stage
}

fn strum(stage: &mut Stage, frames: usize, sides: impl Fn(usize) -> [f32; 2]) -> Vec<f32> {
    let mut out = vec![0.0; frames * 2];
    for block in out.chunks_mut(256) {
        for _ in 0..block.len() / 2 {
            for side in sides(stage.sung) {
                stage.mic.push(side).unwrap();
            }
            stage.sung += 1;
        }
        stage.engine.process(block);
    }
    out
}

#[test]
fn a_guitar_take_is_stereo_in_time_and_untouched_by_the_voice_effects() {
    let mut project = plain_project();
    // All of these would spoil it if the guitar went through them.
    project.voice.tune.on = true;
    project.voice.vocoder.on = true;
    project.voice.gate = fader_core::singing::VOICE_GATE_MAX;
    let late = 1_440;
    let beat = BAR / 4;
    let sides = |i: usize| {
        let click = f32::from(i >= late && (i - late) % beat < 96);
        // A steady -60 dB under it: a ringing note the voice gate would cut.
        [click * 0.8 + 0.001, click * 0.4 + 0.0005]
    };
    let mut stage = guitar_stage(project);
    strum(&mut stage, BAR, sides);
    let take = VoiceTake::guitar(1, late as f32 / RATE as f32, RATE as f32);
    let room = take.audio.capacity();
    stage.send(Command::RecordVoice(Box::new(take)));
    let mut found = None;
    for _ in 0..60 {
        strum(&mut stage, BAR / 4, sides);
        found = found.or_else(|| stage.take());
    }
    let take = found.expect("the take finishes");
    let right = take.right.as_ref().expect("two sides");
    assert!(take.finished && !take.is_silent());
    assert_eq!((take.audio.len(), right.len()), (BAR, BAR));
    assert_eq!(take.audio.capacity(), room, "nothing was allocated");
    for b in 1..4 {
        let from = b * beat - 2_000;
        let at = (from..from + 4_000)
            .find(|&i| take.audio[i] > 0.4)
            .expect("a click on every beat");
        assert_in_time(&[at as i64 - (b * beat) as i64]);
        assert!((take.audio[at + 40] - 0.801).abs() < 0.01);
        assert!((right[at + 40] - 0.4005).abs() < 0.01);
    }
    let ringing = beat / 2;
    assert!((take.audio[ringing] - 0.001).abs() < 1e-5);
    assert!((right[ringing] - 0.0005).abs() < 1e-5);
}

#[test]
fn a_guitar_is_heard_in_stereo_at_its_own_level_and_leaves_the_keys_alone() {
    let mut project = plain_project();
    project.add_channel(Channel::synth("Keys"));
    project.voice.vocoder.on = true;
    project.voice.level = 0.0;
    project.guitar.level = 1.0;
    let mut stage = guitar_stage(project);
    let out = strum(&mut stage, 9_600, |i| [tone(i), 0.0]);
    let side = |s: usize| out[9_600 + s..].iter().step_by(2).copied();
    assert!(peak(&side(0).collect::<Vec<_>>()) > 0.2);
    assert!(peak(&side(1).collect::<Vec<_>>()) < 1e-4);
    stage.send(Command::SetMonitor(false));
    let quiet = strum(&mut stage, 9_600, |i| [tone(i), 0.0]);
    assert_eq!(peak(&quiet), 0.0);
    stage.handle.midi.push([0x90, 60, 100]).unwrap();
    strum(&mut stage, 256, |_| [0.0; 2]);
    assert!(stage.engine.voices.iter().any(|v| v.active));
}

#[test]
fn the_guitars_gate_works_when_it_is_asked_for() {
    let mut project = plain_project();
    project.guitar.level = 1.0;
    let hum = |i: usize| [tone(i) * 0.01; 2];
    let mut open = guitar_stage(project.clone());
    assert!(peak(&strum(&mut open, 48_000, hum)[48_000..]) > 1e-3);
    project.guitar.gate = -40.0;
    let mut gated = guitar_stage(project);
    assert!(peak(&strum(&mut gated, 48_000, hum)[48_000..]) < 1e-5);
}

#[test]
fn stopping_cancels_a_take_and_no_microphone_means_no_take() {
    let mut stage = Stage::new(plain_project());
    let take = || Command::RecordVoice(Box::new(VoiceTake::new(1, 0.0, RATE as f32)));
    stage.send(take());
    stage.play(BAR + BAR / 2, tone);
    stage.send(Command::Stop);
    stage.play(256, tone);
    let cancelled = stage.take().expect("handed back");
    assert!(!cancelled.finished && !cancelled.audio.is_empty());
    stage.send(Command::SetMic(None));
    stage.send(take());
    stage.play(256, tone);
    assert!(stage.take().is_some_and(|t| !t.finished));
    assert!(!stage.engine.playing, "nothing starts without a microphone");
}

#[test]
fn a_locked_key_keeps_the_vocoder_and_the_keyboard_in_it() {
    let mut project = plain_project();
    let channel = project.add_channel(Channel::synth("Keys"));
    project.key = fader_core::SongKey {
        root: 9,
        scale: fader_core::singing::Scale::Minor,
    };
    // C sharp, which A minor does not have.
    let sounding = |project: &Project, vocoder: bool| {
        let mut project = project.clone();
        project.voice.vocoder.on = vocoder;
        let sung = sing(Vowel::Ah, 1.0, RATE as f32, |_| 130.0);
        // With the vocoder off the voice itself would be heard.
        let voice = |i: usize| if vocoder { sung[i % sung.len()] } else { 0.0 };
        let mut stage = Stage::new(project);
        stage.handle.midi.push([0x90, 61, 100]).unwrap();
        stage.play(9_600, voice);
        let voices = stage.engine.voices.iter().filter(|v| v.active);
        let pitches: Vec<u8> = voices.map(|v| v.pitch).collect();
        // The key let go is the one pressed, whatever it played.
        stage.handle.midi.push([0x80, 61, 0]).unwrap();
        let after = stage.play(96_000, voice);
        assert!(peak(&after[after.len() - 4_800..]) < 1e-3, "it hangs");
        pitches
    };
    assert_eq!(sounding(&project, false), [60]);
    assert!(sounding(&project, true).is_empty(), "the vocoder has it");
    // A pad on the drum channel plays its sound as it is.
    let mut stage = Stage::new(project.clone());
    let pad = 36 + channel as u8;
    stage.handle.midi.push([0x99, pad, 100]).unwrap();
    stage.play(256, |_| 0.0);
    let pad = stage.engine.voices.iter().find(|v| v.active).unwrap();
    assert_eq!(pad.pitch, fader_core::ROOT_NOTE);
    project.key_lock = false;
    assert_eq!(sounding(&project, false), [61]);
}

#[test]
fn a_locked_vocoder_sings_the_nearest_note_in_the_key() {
    let sung = sing(Vowel::Ah, 1.0, RATE as f32, |_| 130.0);
    let play = |key: u8, lock: bool| {
        let mut project = plain_project();
        project.voice.vocoder.on = true;
        project.key.root = 9;
        project.key.scale = fader_core::singing::Scale::Minor;
        project.key_lock = lock;
        let mut stage = Stage::new(project);
        stage.handle.midi.push([0x90, key, 100]).unwrap();
        stage.play(24_000, |i| sung[i % sung.len()])
    };
    let c = play(60, false);
    assert!(peak(&c) > 0.05);
    assert_eq!(play(61, true), c, "C sharp sings C");
    assert_ne!(play(61, false), c, "and itself with the lock off");
}
