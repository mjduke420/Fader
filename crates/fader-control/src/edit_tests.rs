use super::*;
use fader_core::{Instrument, Wave, ROOT_NOTE, TICKS_PER_BAR};

fn op(text: &str) -> Op {
    serde_json::from_str(text).expect("valid op")
}

fn edit(project: &Project, text: &str) -> Project {
    apply(project, &op(text), &[])
        .expect("edit works")
        .project
        .expect("the project changed")
}

fn starter() -> Project {
    let mut p = Project::new();
    p.add_channel(Channel::synth("Lead"));
    p
}

#[test]
fn set_steps_replaces_the_channels_steps() {
    let p = edit(
        &starter(),
        r#"{"op":"set_steps","pattern":0,"channel":0,"steps":[0,4,8,12]}"#,
    );
    let notes = p.patterns[0].notes(0);
    assert_eq!(notes.len(), 4);
    assert!(notes
        .iter()
        .all(|n| n.pitch == ROOT_NOTE && n.len == TICKS_PER_STEP));
    assert!(p.step_on(0, 0, 12));
    let p = edit(
        &p,
        r#"{"op":"set_steps","pattern":0,"channel":0,"steps":[2]}"#,
    );
    assert_eq!(p.patterns[0].notes(0).len(), 1);
}

#[test]
fn notes_past_the_end_lengthen_the_pattern() {
    let p = edit(
        &starter(),
        r#"{"op":"set_notes","pattern":0,"channel":0,"notes":[
            {"step":0,"length":2,"pitch":36},
            {"step":30.5,"pitch":43,"velocity":90,"slide":true}]}"#,
    );
    assert_eq!(p.patterns[0].bars, 2);
    let last = &p.patterns[0].notes(0)[1];
    assert_eq!(
        (last.start, last.pitch, last.vel, last.slide),
        (732, 43, 90, true)
    );
}

#[test]
fn bad_notes_and_indexes_are_refused_with_a_reason() {
    let p = starter();
    for bad in [
        r#"{"op":"set_steps","pattern":0,"channel":5,"steps":[0]}"#,
        r#"{"op":"set_steps","pattern":9,"channel":0,"steps":[0]}"#,
        r#"{"op":"set_steps","pattern":0,"channel":0,"steps":[999]}"#,
        r#"{"op":"set_notes","pattern":0,"channel":0,"notes":[{"step":0,"pitch":200}]}"#,
        r#"{"op":"set_tempo","bpm":1000}"#,
        r#"{"op":"update_channel","channel":0,"changes":{"volume":"loud"}}"#,
        r#"{"op":"update_channel","channel":0,"changes":3}"#,
    ] {
        let error = apply(&p, &op(bad), &[]).expect_err(bad);
        assert!(!error.is_empty());
    }
}

#[test]
fn update_channel_merges_only_the_given_fields() {
    let p = edit(
        &starter(),
        r#"{"op":"update_channel","channel":0,"changes":{"volume":0.5,
            "instrument":{"Synth":{"cutoff":900.0}}}}"#,
    );
    let channel = &p.channels[0];
    assert_eq!(channel.volume, 0.5);
    let Instrument::Synth(synth) = &channel.instrument else {
        panic!("still a synth");
    };
    assert_eq!(synth.cutoff, 900.0);
    assert_eq!(synth.osc[0].wave, Wave::Saw, "untouched fields stay");
}

#[test]
fn ai_can_add_a_bass_synth_and_shape_it() {
    let p = edit(
        &Project::new(),
        r#"{"op":"add_channel","name":"Reese","instrument":{"kind":"bass"},"mixer_track":2}"#,
    );
    assert_eq!(p.channels[0].mixer_track, 2);
    let p = edit(
        &p,
        r#"{"op":"update_channel","channel":0,"changes":{"instrument":{"Bass":{"reese":0.8,"glide":5.0}}}}"#,
    );
    let Instrument::Bass(bass) = &p.channels[0].instrument else {
        panic!("a bass");
    };
    assert_eq!(bass.reese, 0.8);
    assert_eq!(
        bass.glide,
        fader_core::BASS_MAX_GLIDE,
        "out-of-range values are clamped"
    );
}

#[test]
fn the_reply_shows_the_value_actually_kept() {
    let reply = apply(
        &starter(),
        &op(r#"{"op":"update_channel","channel":0,"changes":{"volume":5.0}}"#),
        &[],
    )
    .expect("applies");
    assert_eq!(reply.result["volume"], 1.25);
}

#[test]
fn ai_can_switch_on_the_amp_and_crusher() {
    let p = edit(
        &Project::new(),
        r#"{"op":"update_mixer_track","track":1,"changes":{"fx":{
            "amp":{"on":true,"gain":0.9},"crush":{"on":true,"bits":6}}}}"#,
    );
    let fx = &p.mixer[1].fx;
    assert!(fx.amp.on && fx.crush.on);
    assert_eq!((fx.amp.gain, fx.crush.bits), (0.9, 6.0));
    assert!(fx.amp.cab, "the rest of the amp keeps its defaults");
}

#[test]
fn routing_through_a_merge_patch_cannot_make_a_loop() {
    let p = edit(
        &Project::new(),
        r#"{"op":"update_mixer_track","track":1,"changes":{"output":2}}"#,
    );
    assert_eq!(p.mixer[1].output, 2);
    let loop_back = op(r#"{"op":"update_mixer_track","track":2,"changes":{"output":1}}"#);
    assert!(apply(&p, &loop_back, &[]).is_err());
}

#[test]
fn samplers_take_kit_sounds_by_name() {
    let library = std::env::temp_dir().join(format!("fader-control-kit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&library);
    kit::install(&library).expect("kit");
    let libraries = [library.clone()];
    let add = |text: &str| apply(&Project::new(), &op(text), &libraries);
    let p = add(r#"{"op":"add_channel","name":"Keys","instrument":{"kind":"sampler","sound":"electric piano"}}"#)
        .expect("adds")
        .project
        .expect("changed");
    let Instrument::Sampler(params) = &p.channels[0].instrument else {
        panic!("a sampler");
    };
    assert!(!params.one_shot, "kit instruments are held, not one-shots");
    assert!(add(
        r#"{"op":"add_channel","name":"X","instrument":{"kind":"sampler","sound":"Banjo"}}"#
    )
    .is_err());
    let _ = std::fs::remove_dir_all(&library);
}

#[test]
fn reading_and_transport_leave_the_project_alone() {
    let p = starter();
    let read = apply(&p, &Op::GetProject, &[]).expect("reads");
    assert!(read.project.is_none());
    assert_eq!(read.result["channels"][0]["name"], "Lead");
    let play = apply(&p, &Op::Play { song: true }, &[]).expect("plays");
    assert_eq!(play.transport, Some(Transport::Play { song: true }));
    assert!(play.project.is_none());
}

#[test]
fn arrange_places_patterns_on_the_playlist() {
    let p = edit(
        &starter(),
        r#"{"op":"arrange","clips":[{"pattern":0,"track":0,"bar":0},{"pattern":0,"track":1,"bar":4}]}"#,
    );
    assert_eq!(p.clips.len(), 2);
    assert_eq!(p.song_ticks(), 5 * TICKS_PER_BAR);
    let bad = op(r#"{"op":"arrange","clips":[{"pattern":3,"track":0,"bar":0}]}"#);
    assert!(apply(&p, &bad, &[]).is_err());
}

#[test]
fn set_swing_swings_a_pattern_and_refuses_too_much() {
    let p = edit(&starter(), r#"{"op":"set_swing","pattern":0,"swing":0.66}"#);
    assert_eq!(p.patterns[0].swing, 0.66);
    let too_much = apply(
        &starter(),
        &op(r#"{"op":"set_swing","pattern":0,"swing":1.5}"#),
        &[],
    );
    assert!(too_much.is_err());
    let missing = apply(
        &starter(),
        &op(r#"{"op":"set_swing","pattern":4,"swing":0.5}"#),
        &[],
    );
    assert!(missing.is_err());
}

#[test]
fn the_sampler_ducker_and_limiter_settings_change_with_partial_objects() {
    let mut start = Project::new();
    start.add_channel(Channel::sampler("808", None));
    let p = edit(
        &start,
        r#"{"op":"update_channel","channel":0,"changes":{"instrument":{"Sampler":{"tune":-3.5,"cut":2,"mono":true,"glide":0.08}}}}"#,
    );
    let Instrument::Sampler(s) = &p.channels[0].instrument else {
        panic!("not a sampler");
    };
    assert_eq!((s.tune, s.cut, s.mono, s.glide), (-3.5, 2, true, 0.08));
    let p = edit(
        &p,
        r#"{"op":"update_mixer_track","track":1,"changes":{"fx":{"duck":{"on":true,"source":0,"depth":0.7},"limiter":{"on":true,"gain_db":4}}}}"#,
    );
    let fx = &p.mixer[1].fx;
    assert!(fx.duck.on && fx.limiter.on);
    assert_eq!(
        (fx.duck.source, fx.duck.depth, fx.limiter.gain_db),
        (Some(0), 0.7, 4.0)
    );
}

#[test]
fn a_channel_can_start_from_a_preset() {
    let add = |preset: &str| {
        let op = serde_json::from_value(json!({
            "op": "add_channel", "name": "Low", "instrument": {"kind": "bass", "preset": preset},
        }));
        apply(&Project::new(), &op.expect("an op"), &[])
    };
    let project = add("808").expect("added").project.expect("a project");
    assert_eq!(project.channels[0].name, "Low");
    let wanted = fader_core::presets::bass_channel("808").expect("808");
    assert_eq!(project.channels[0].instrument, wanted.instrument);
    let error = add("909").expect_err("no such preset");
    assert!(error.contains("Reese"), "{error}");
}

#[test]
fn set_key_names_the_key_and_refuses_a_thirteenth_note() {
    let p = edit(&starter(), r#"{"op":"set_key","root":9,"scale":"Minor"}"#);
    assert_eq!(p.key.root, 9);
    assert!(apply(
        &starter(),
        &op(r#"{"op":"set_key","root":12,"scale":"Minor"}"#),
        &[]
    )
    .is_err());
}
