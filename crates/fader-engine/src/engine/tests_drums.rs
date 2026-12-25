//! Tests for the engine's beat-making tools: the sampler's tuning, start,
//! reverse and envelope, cut groups, mono 808 glides, swing, the ducker and
//! the master limiter.

use super::*;
use fader_core::{Channel, Instrument, Note, SamplerParams, TICKS_PER_STEP};

const RATE: u32 = 48_000;
/// At 120 bpm one step is 6000 frames and one beat 24000.
const STEP: usize = 6_000;
const BEAT: usize = 24_000;

fn sample(frames: usize, value: impl Fn(usize) -> f32) -> Arc<Sample> {
    Arc::new(Sample {
        data: (0..frames).flat_map(|i| [value(i), value(i)]).collect(),
        rate: RATE,
        stretch: 1.0,
    })
}

/// A steady tone a second long: easy to measure the level of.
fn pad() -> Arc<Sample> {
    sample(RATE as usize, |_| 1.0)
}

/// A rising ramp, so where it is read from shows in the level.
fn ramp(frames: usize) -> Arc<Sample> {
    sample(frames, move |i| i as f32 / frames as f32)
}

/// 120 bpm, no master limiter, one sampler channel with these settings
/// playing a one-step note at each of `steps`.
fn sampler_project(params: SamplerParams, steps: &[u32]) -> Project {
    let mut p = Project::new();
    p.bpm = 120.0;
    p.mixer[0].fx.limiter.on = false;
    let mut channel = Channel::sampler("Sampler", None);
    channel.instrument = Instrument::Sampler(params);
    p.add_channel(channel);
    for &step in steps {
        p.toggle_step(0, 0, step);
    }
    p
}

fn render(project: Project, samples: Vec<Arc<Sample>>, seconds: f32) -> Vec<f32> {
    let samples = samples.into_iter().map(Some).collect();
    let mut out = render_offline(Snapshot::new(project, samples), RATE, false, 0, seconds);
    out.truncate((seconds * RATE as f32) as usize * 2);
    out
}

fn left(out: &[f32], frame: usize) -> f32 {
    out[frame * 2].abs()
}

fn right(out: &[f32], frame: usize) -> f32 {
    out[frame * 2 + 1].abs()
}

/// How many frames make any sound.
fn sounding(out: &[f32]) -> usize {
    out.chunks_exact(2).filter(|f| f[0].abs() > 1e-4).count()
}

#[test]
fn tuning_up_an_octave_plays_the_sample_twice_as_fast() {
    let plain = render(
        sampler_project(SamplerParams::default(), &[0]),
        vec![ramp(4_800)],
        0.2,
    );
    let tuned = SamplerParams {
        tune: 12.0,
        ..SamplerParams::default()
    };
    let up = render(sampler_project(tuned, &[0]), vec![ramp(4_800)], 0.2);
    let (plain, up) = (sounding(&plain), sounding(&up));
    assert!(up.abs_diff(plain / 2) <= 2, "{up} frames against {plain}");
}

#[test]
fn a_reversed_sample_starts_from_its_end() {
    let reversed = SamplerParams {
        reverse: true,
        ..SamplerParams::default()
    };
    let out = render(sampler_project(reversed, &[0]), vec![ramp(4_800)], 0.2);
    assert!(left(&out, 1) > left(&out, 2_000), "it falls");
    // Channel 0.8, velocity 100 and the master's 0.8 bring a full-scale
    // frame down to about 0.45.
    assert!(left(&out, 1) > 0.44, "from the top of the ramp");
    assert!(sounding(&out).abs_diff(4_800) <= 2, "and plays all of it");
}

#[test]
fn a_start_point_skips_into_the_sample() {
    let halfway = SamplerParams {
        start: 0.5,
        ..SamplerParams::default()
    };
    let whole = render(
        sampler_project(SamplerParams::default(), &[0]),
        vec![ramp(4_800)],
        0.2,
    );
    let half = render(sampler_project(halfway, &[0]), vec![ramp(4_800)], 0.2);
    assert!(sounding(&half).abs_diff(2_400) <= 2);
    let (top, middle) = (left(&whole, 4_700), left(&half, 2_300));
    assert!(
        (top - middle).abs() < 0.01,
        "both end on the same part of the ramp"
    );
}

#[test]
fn a_decay_fades_a_long_sample_out_early() {
    let short = SamplerParams {
        decay: 0.1,
        ..SamplerParams::default()
    };
    let out = render(sampler_project(short, &[0]), vec![pad()], 0.5);
    let start = left(&out, 10);
    assert!(start > 0.3);
    assert!(left(&out, 4_800) < start * 0.01, "-40 dB by its time");
    assert!(
        sounding(&out) < RATE as usize / 4,
        "and finished long before the sample"
    );
}

#[test]
fn an_attack_fades_the_sample_in() {
    let soft = SamplerParams {
        attack: 0.05,
        ..SamplerParams::default()
    };
    let out = render(sampler_project(soft, &[0]), vec![pad()], 0.2);
    assert!(left(&out, 10) < left(&out, 3_600) * 0.1);
}

/// A long tone on channel 0 (hard left) at step 0 and on channel 1 (hard
/// right) at step 1, both in cut group `group`.
fn cut_pair(group: u8) -> Vec<f32> {
    let params = SamplerParams {
        cut: group,
        ..SamplerParams::default()
    };
    let mut p = sampler_project(params.clone(), &[0]);
    p.channels[0].pan = -1.0;
    let mut second = Channel::sampler("Closed hat", None);
    second.instrument = Instrument::Sampler(params);
    second.pan = 1.0;
    p.add_channel(second);
    p.toggle_step(0, 1, 1);
    render(p, vec![pad(), pad()], 0.3)
}

#[test]
fn a_note_in_a_cut_group_stops_the_others_in_it() {
    let out = cut_pair(1);
    assert!(
        left(&out, STEP - 10) > 0.3,
        "the first sounds until the second"
    );
    assert!(right(&out, STEP + 500) > 0.3, "the second sounds");
    assert!(left(&out, STEP + 500) < 1e-4, "and the first has stopped");
}

#[test]
fn without_a_cut_group_both_ring_on() {
    let out = cut_pair(0);
    assert!(left(&out, STEP + 500) > 0.3);
    assert!(right(&out, STEP + 500) > 0.3);
}

#[test]
fn a_mono_sampler_stops_its_last_note_and_a_poly_one_layers_them() {
    let play = |mono: bool| {
        let params = SamplerParams {
            mono,
            ..SamplerParams::default()
        };
        let project = sampler_project(params, &[0, 1]);
        let (mut engine, mut handle) = super_engine(project, vec![Some(pad())]);
        handle.commands.push(Command::Play).ok().unwrap();
        let mut out = vec![0.0; (STEP + 1_000) * 2];
        engine.process(&mut out);
        engine.voices.iter().filter(|v| v.active).count()
    };
    assert_eq!(play(true), 1);
    assert_eq!(play(false), 2);
}

#[test]
fn a_mono_sampler_with_glide_slides_overlapping_notes() {
    let params = SamplerParams {
        mono: true,
        glide: 0.05,
        ..SamplerParams::default()
    };
    let mut project = sampler_project(params, &[]);
    let note = |step: u32, len: u32, pitch: u8| Note {
        start: step * TICKS_PER_STEP,
        len: len * TICKS_PER_STEP,
        pitch,
        vel: 100,
        pan: 0.0,
        slide: false,
    };
    *project.patterns[0].notes_mut(0) = vec![note(0, 4, 48), note(2, 2, 55)];
    let (mut engine, mut handle) = super_engine(project, vec![Some(pad())]);
    handle.commands.push(Command::Play).ok().unwrap();
    let mut out = vec![0.0; (STEP * 2 + 500) * 2];
    engine.process(&mut out);
    let playing: Vec<&Voice> = engine.voices.iter().filter(|v| v.active).collect();
    assert_eq!(
        playing.len(),
        1,
        "one voice glides instead of a second starting"
    );
    assert_eq!(playing[0].slide_target(), 7.0);
}

fn super_engine(project: Project, samples: Vec<Option<Arc<Sample>>>) -> (Engine, EngineHandle) {
    let (mut engine, mut handle) = Engine::new(RATE, Arc::new(Shared::new()));
    let snapshot = Box::new(Snapshot::new(project, samples));
    handle
        .commands
        .push(Command::SetSnapshot(snapshot))
        .ok()
        .unwrap();
    engine.process(&mut [0.0; 2]);
    (engine, handle)
}

fn first_sound(out: &[f32]) -> Option<usize> {
    out.chunks_exact(2).position(|f| f[0].abs() > 1e-4)
}

#[test]
fn swing_pushes_the_offbeat_sixteenth_late_and_leaves_the_downbeat() {
    let mut on_beat = sampler_project(SamplerParams::default(), &[0]);
    on_beat.patterns[0].swing = 1.0;
    let out = render(on_beat, vec![ramp(100)], 0.1);
    assert_eq!(
        first_sound(&out),
        Some(1),
        "the ramp's first frame is silent"
    );
    let mut offbeat = sampler_project(SamplerParams::default(), &[1]);
    offbeat.patterns[0].swing = 1.0;
    let out = render(offbeat, vec![ramp(100)], 0.3);
    assert_eq!(first_sound(&out), Some(STEP * 3 / 2 + 1));
}

/// A pad on insert 2, ducked; a kick on insert 1 (muted there, so only the
/// pad is heard) at step `kick_step`.
fn ducked_pad(source: Option<usize>, kick_step: u32) -> Vec<f32> {
    let mut p = sampler_project(SamplerParams::default(), &[kick_step]);
    p.channels[0].mixer_track = 1;
    p.mixer[1].mute = true;
    let mut pad_channel = Channel::sampler("Pad", None);
    pad_channel.mixer_track = 2;
    p.add_channel(pad_channel);
    p.toggle_step(0, 1, 0);
    p.mixer[2].fx.duck = fader_core::DuckFx {
        on: true,
        source,
        depth: 0.9,
        release: 0.2,
        shape: 0.5,
    };
    render(p, vec![ramp(100), pad()], 1.2)
}

#[test]
fn a_ducker_dips_its_track_when_the_kick_plays_then_lets_it_back_up() {
    let out = ducked_pad(Some(0), 2);
    let before = left(&out, STEP * 2 - 100);
    assert!(before > 0.3);
    assert!(
        left(&out, STEP * 2 + 200) < before * 0.2,
        "down with the kick"
    );
    assert!(
        left(&out, STEP * 2 + 12_000) > before * 0.95,
        "back up after its release"
    );
}

#[test]
fn a_ducker_with_no_kick_dips_on_every_beat() {
    let out = ducked_pad(None, 2);
    let level = left(&out, BEAT - 100);
    assert!(level > 0.3);
    assert!(left(&out, BEAT + 200) < level * 0.2, "down on beat two");
    assert!(
        left(&out, BEAT * 2 + 200) < level * 0.2,
        "and on beat three"
    );
}

#[test]
fn the_master_limiter_keeps_a_loud_mix_under_its_ceiling() {
    let mut p = sampler_project(SamplerParams::default(), &[0]);
    p.channels[0].volume = 1.25;
    p.mixer[0].volume = 1.25;
    p.mixer[0].fx.limiter = fader_core::LimiterFx {
        on: true,
        ceiling_db: -3.0,
        ..fader_core::LimiterFx::default()
    };
    let out = render(p, vec![pad()], 0.5);
    let loudest = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    assert!(loudest <= 0.708, "{loudest}");
    assert!(loudest > 0.6, "and still loud: {loudest}");
}

#[test]
fn every_beat_is_found_whatever_the_tempo() {
    for bpm in [120.0, 123.0, 128.0, 140.0, 174.0] {
        let mut project = Project::new();
        project.bpm = bpm;
        let (mut engine, _handle) = super_engine(project, vec![]);
        let ticks_per_frame = f64::from(bpm) * PPQ as f64 / (60.0 * f64::from(RATE));
        let blocks = 20_000;
        let found = (0..blocks)
            .filter(|_| {
                let hit = engine.next_multiple(PPQ, BLOCK).0.is_some();
                engine.pos += BLOCK as f64 * ticks_per_frame;
                hit
            })
            .count();
        let beats = (engine.pos / PPQ as f64).ceil() as usize;
        assert_eq!(found, beats, "{bpm} bpm");
    }
}

#[test]
fn a_note_let_go_during_a_slow_attack_still_dies_away() {
    let pad_like = SamplerParams {
        one_shot: false,
        attack: 0.2,
        release: 0.05,
        ..SamplerParams::default()
    };
    let out = render(sampler_project(pad_like, &[0]), vec![pad()], 0.9);
    assert!(left(&out, 2_000) > 0.0, "it sounds");
    // Let go at 0.125 s; a 0.05 s release is down 80 dB within half a second.
    assert!(
        left(&out, RATE as usize * 17 / 20) < 1e-4,
        "and is gone after its release"
    );
}

#[test]
fn notes_in_a_cut_group_starting_together_leave_only_the_last() {
    let params = SamplerParams {
        cut: 1,
        ..SamplerParams::default()
    };
    let mut p = sampler_project(params.clone(), &[0]);
    p.channels[0].pan = -1.0;
    let mut second = Channel::sampler("Closed hat", None);
    second.instrument = Instrument::Sampler(params);
    second.pan = 1.0;
    p.add_channel(second);
    p.toggle_step(0, 1, 0);
    let out = render(p, vec![pad(), pad()], 0.1);
    assert!(right(&out, 10) > 0.3);
    assert!(
        left(&out, 10) < 1e-4,
        "the cut one never sounds, not even a fade"
    );
}

#[test]
fn a_glide_note_triggers_a_ducker_when_it_starts() {
    let params = SamplerParams {
        mono: true,
        glide: 0.05,
        ..SamplerParams::default()
    };
    let mut project = sampler_project(params, &[]);
    let note = |start: u32, len: u32, pitch: u8| Note {
        start,
        len,
        pitch,
        vel: 100,
        pan: 0.0,
        slide: false,
    };
    // The second note glides in half a beat (12000 frames) in, which is a
    // few frames into a block rather than at its start.
    *project.patterns[0].notes_mut(0) = vec![note(0, 96, 48), note(48, 48, 55)];
    let (mut engine, mut handle) = super_engine(project, vec![Some(pad())]);
    handle.commands.push(Command::Play).ok().unwrap();
    let glide_frame = 12_000;
    let mut out = vec![0.0; (glide_frame / BLOCK * BLOCK) * 2];
    engine.process(&mut out);
    let mut block = vec![0.0; BLOCK * 2];
    engine.process(&mut block);
    assert_eq!(engine.hits[0], Some((glide_frame % BLOCK) as u32));
}
