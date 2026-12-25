//! Recordings on the playlist, following the tempo, and sliced breaks.

use super::*;
use fader_core::{Channel, Clip};

const RATE: u32 = 48_000;

/// A steady tone, so its pitch and any gap can be told.
fn tone(seconds: f32) -> Arc<Sample> {
    let frames = (seconds * RATE as f32) as usize;
    Arc::new(Sample {
        data: (0..frames)
            .flat_map(|i| {
                let v = (std::f32::consts::TAU * 480.0 * i as f32 / RATE as f32).sin() * 0.5;
                [v, v]
            })
            .collect(),
        rate: RATE,
        stretch: 1.0,
    })
}

/// Four hits a second, each at a pitch of its own, over two seconds.
fn break_loop() -> Arc<Sample> {
    let data = (0..RATE * 2).flat_map(|i| {
        let (hit, t) = (i / (RATE / 4), (i % (RATE / 4)) as f32 / RATE as f32);
        let hz = 300.0 + 150.0 * hit as f32;
        let v = (std::f32::consts::TAU * hz * t).sin() * (-t * 12.0).exp() * 0.5;
        [v, v]
    });
    Arc::new(Sample {
        data: data.collect(),
        rate: RATE,
        stretch: 1.0,
    })
}

/// At 120 bpm a bar is two seconds.
fn project() -> Project {
    let mut p = Project::new();
    p.bpm = 120.0;
    p.mixer[0].fx.limiter.on = false;
    p
}

fn with_clip(seconds: f32) -> Project {
    let mut p = project();
    p.add_audio_clip("Take", "/t.wav".into(), seconds.into(), 0, 0);
    p
}

fn song(p: &Project, sample: &Arc<Sample>) -> Vec<f32> {
    let audio = p.audio.iter().map(|_| Some(sample.clone())).collect();
    let snap = Snapshot::new(p.clone(), Vec::new()).with_audio(audio);
    left(&render_offline(snap, RATE, true, 0, 0.5))
}

fn left(audio: &[f32]) -> Vec<f32> {
    audio.iter().step_by(2).copied().collect()
}

fn peak(audio: &[f32]) -> f32 {
    audio.iter().fold(0.0, |m, s| m.max(s.abs()))
}

fn pitch(audio: &[f32]) -> f32 {
    let count = audio.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0);
    count.count() as f32 * RATE as f32 / audio.len() as f32
}

/// The biggest jump from one sample to the next.
fn jump(audio: &[f32]) -> f32 {
    audio
        .windows(2)
        .fold(0.0, |m, w| m.max((w[1] - w[0]).abs()))
}

#[test]
fn a_recording_plays_where_it_sits_and_only_there() {
    let mut p = with_clip(1.0);
    p.audio[0].start = PPQ;
    let audio = song(&p, &tone(1.0));
    assert_eq!(peak(&audio[..23_990]), 0.0);
    assert!((pitch(&audio[24_100..71_900]) - 480.0).abs() < 2.0);
    assert_eq!(peak(&audio[72_010..]), 0.0);
    p.audio[0].mute = true;
    assert_eq!(peak(&song(&p, &tone(1.0))), 0.0);
}

#[test]
fn a_split_recording_sounds_as_it_did() {
    let whole = with_clip(1.0);
    let mut cut = whole.clone();
    assert!(cut.split_audio_clip(0, PPQ));
    let (a, b) = (song(&whole, &tone(1.0)), song(&cut, &tone(1.0)));
    assert_eq!(a.len(), b.len());
    // All but the few milliseconds of fade at the cut.
    let differ = a.iter().zip(&b).filter(|(a, b)| (*a - *b).abs() > 1e-3);
    assert!(differ.count() < 250);
    assert!(jump(&b) < 0.05, "a click of {}", jump(&b));
}

#[test]
fn a_recording_follows_the_tempo_at_its_own_pitch() {
    let mut p = with_clip(2.0);
    p.audio[0].follow_bpm = 120.0;
    p.bpm = 90.0;
    let clip = &p.audio[0];
    let stretch = fader_core::stretch_for(clip.follow_bpm, clip.tune, p.bpm);
    let copy = Arc::new(tone(2.0).stretched(stretch));
    // Still one bar, which now takes two and two thirds seconds.
    let audio = song(&p, &copy);
    assert!((pitch(&audio[4_800..120_000]) - 480.0).abs() < 5.0);
    assert!(peak(&audio[124_000..127_000]) > 0.3);
    // Not stretched yet, it keeps time all the same.
    let early = song(&p, &tone(2.0));
    assert!((pitch(&early[4_800..120_000]) - 360.0).abs() < 5.0);
    assert!(peak(&early[124_000..127_000]) > 0.3);
}

#[test]
fn a_tuned_recording_keeps_its_length() {
    let mut p = with_clip(2.0);
    p.audio[0].tune = 12.0;
    let copy = Arc::new(tone(2.0).stretched(fader_core::stretch_for(0.0, 12.0, 120.0)));
    let audio = song(&p, &copy);
    assert!((pitch(&audio[4_800..90_000]) - 960.0).abs() < 8.0);
    assert!(peak(&audio[93_000..95_000]) > 0.3, "to the end of its bar");
}

#[test]
fn a_vocal_in_a_pattern_follows_the_tempo_too() {
    let mut p = project();
    let place = fader_core::singing::VocalPlace::Pattern;
    let added = p.add_vocal("Vocal", "/v.wav".into(), 1, place).unwrap();
    let play = |p: &Project, sample: Arc<Sample>| {
        let snap = Snapshot::new(p.clone(), vec![Some(sample)]);
        left(&render_offline(snap, RATE, false, added.pattern, 0.0))
    };
    let at_home = play(&p, tone(2.0));
    assert!((pitch(&at_home[4_800..90_000]) - 480.0).abs() < 2.0);
    p.bpm = 90.0;
    let stretched = Arc::new(tone(2.0).stretched(120.0 / 90.0));
    let slower = play(&p, stretched);
    assert!((pitch(&slower[4_800..120_000]) - 480.0).abs() < 5.0);
    assert!(
        peak(&slower[120_000..126_000]) > 0.2,
        "to the end of the bar"
    );
}

#[test]
fn stopping_and_jumping_do_not_click() {
    let p = with_clip(8.0);
    let (mut engine, mut handle) = Engine::new(RATE, Arc::new(Shared::new()));
    let snap = Snapshot::new(p, Vec::new()).with_audio(vec![Some(tone(8.0))]);
    let mut out = Vec::new();
    for command in [
        Some(Command::SetSnapshot(Box::new(snap))),
        Some(Command::SetSongMode(true)),
        Some(Command::Play),
        None,
        Some(Command::Seek(777)),
        None,
        Some(Command::Stop),
        None,
    ] {
        match command {
            Some(command) => handle.commands.push(command).ok().unwrap(),
            None => {
                let mut part = vec![0.0; 2 * 5_000];
                engine.process(&mut part);
                out.extend(part);
            }
        }
    }
    let audio = left(&out);
    assert!(peak(&audio[2_000..9_900]) > 0.3, "it plays");
    assert!(jump(&audio) < 0.06, "a click of {}", jump(&audio));
    assert_eq!(peak(&audio[10_200..]), 0.0, "stopped");
}

#[test]
fn the_song_goes_round_without_a_gap() {
    let p = with_clip(2.0);
    let (mut engine, mut handle) = Engine::new(RATE, Arc::new(Shared::new()));
    let snap = Snapshot::new(p, Vec::new()).with_audio(vec![Some(tone(2.0))]);
    for command in [
        Command::SetSnapshot(Box::new(snap)),
        Command::SetSongMode(true),
        Command::Play,
    ] {
        handle.commands.push(command).ok().unwrap();
    }
    let mut out = vec![0.0; RATE as usize * 2 * 5];
    engine.process(&mut out);
    let audio = left(&out);
    for bar in 1..3 {
        let at = bar * 96_000;
        assert!(peak(&audio[at - 400..at - 100]) > 0.3, "before bar {bar}");
        assert!(peak(&audio[at + 64..at + 400]) > 0.3, "after bar {bar}");
    }
}

#[test]
fn a_sliced_break_plays_back_as_the_loop_it_was() {
    let mut p = project();
    let starts: Vec<f32> = (0..8).map(|i| i as f32 / 8.0).collect();
    let (pattern, channel) = p.add_break("Loop", "/l.wav".into(), 2.0, &starts).unwrap();
    let play = |p: &Project| {
        let snap = Snapshot::new(p.clone(), vec![Some(break_loop())]);
        left(&render_offline(snap, RATE, false, pattern, 0.0))
    };
    let audio = play(&p);
    let source = left(&break_loop().data);
    let volume = p.channels[channel].volume * p.mixer[0].volume;
    let differ = audio
        .iter()
        .zip(&source)
        .filter(|(a, b)| (*a - *b * volume).abs() > 0.02);
    let share = differ.count() as f32 / audio.len() as f32;
    assert!(share < 0.02, "{share} of it differs");
    // Swap the first two notes' keys: the second hit now comes first.
    let notes = p.patterns[pattern].notes_mut(channel);
    (notes[0].pitch, notes[1].pitch) = (notes[1].pitch, notes[0].pitch);
    let hz = pitch(&play(&p)[..4_800]);
    assert!((hz - 450.0).abs() < 25.0, "{hz}");
    // A key with no slice is silent.
    p.patterns[pattern].notes_mut(channel).truncate(1);
    p.patterns[pattern].notes_mut(channel)[0].pitch = 59;
    assert_eq!(peak(&play(&p)), 0.0);
}

#[test]
fn patterns_and_recordings_play_together() {
    let mut p = with_clip(1.0);
    let synth = p.add_channel(Channel::synth("Synth"));
    p.toggle_step(0, synth, 8);
    p.clips.push(Clip {
        pattern: 0,
        track: 1,
        bar: 0,
    });
    let audio = song(&p, &tone(1.0));
    assert!(peak(&audio[..40_000]) > 0.3);
    assert!(peak(&audio[48_500..50_000]) > 0.02);
}
