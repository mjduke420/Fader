use super::*;
use fader_engine::kit;

#[test]
fn starter_project_has_a_beat_even_without_a_library() {
    let project = starter_project(&[]);
    assert_eq!(project.channels.len(), 5);
    assert!(project.step_on(0, 0, 0));
    assert!(!project.patterns[0].notes(4).is_empty());
    assert_eq!(project.clips.len(), 4);
    let cut = |c: usize| match &project.channels[c].instrument {
        Instrument::Sampler(p) => p.cut,
        _ => 0,
    };
    assert_eq!(
        (cut(0), cut(2), cut(3)),
        (0, 1, 1),
        "the hats cut each other"
    );
    let mut checked = project.clone();
    checked.sanitize();
    assert_eq!(checked, project);
}

#[test]
fn starter_project_uses_and_plays_the_built_in_kit() {
    let root = std::env::temp_dir().join(format!("fader-starter-kit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    kit::install(&root).expect("kit installs");
    let project = starter_project(std::slice::from_ref(&root));
    let samples: Vec<Option<Arc<Sample>>> = project
        .channels
        .iter()
        .map(|c| match &c.instrument {
            Instrument::Sampler(p) => p
                .path
                .as_ref()
                .map(|p| Arc::new(Sample::load(p).expect("kit sample loads"))),
            Instrument::Synth(_) | Instrument::Bass(_) | Instrument::Plugin(_) => None,
        })
        .collect();
    assert_eq!(samples.iter().filter(|s| s.is_some()).count(), 4);
    let audio =
        fader_engine::render_offline(Snapshot::new(project, samples), 48_000, false, 0, 1.0);
    let peak = audio.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    assert!(peak > 0.2 && peak <= 1.0, "peak was {peak}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn kit_instruments_load_pitched_and_drums_as_one_shots() {
    let lib = Path::new("/lib");
    let bass = kit::sound("Bass Pluck").expect("bass").path_in(lib);
    let Instrument::Sampler(params) = sampler_for("Bass", &bass).instrument else {
        panic!("not a sampler");
    };
    assert_eq!((params.root, params.one_shot), (36, false));
    let kick = kit::sound("Kick").expect("kick").path_in(lib);
    let Instrument::Sampler(params) = sampler_for("Kick", &kick).instrument else {
        panic!("not a sampler");
    };
    assert!(params.one_shot);
}

/// Renders the starter beat with real samples from a library on disk:
/// `FADER_LIBRARY=<folder> cargo test -p fader-app -- --ignored`
#[test]
#[ignore = "needs a sample library on disk"]
fn starter_project_renders_audibly_with_a_real_library() {
    let root = PathBuf::from(
        std::env::var("FADER_LIBRARY").expect("set FADER_LIBRARY to a sample folder"),
    );
    let project = starter_project(&[root]);
    let samples: Vec<Option<Arc<Sample>>> = project
        .channels
        .iter()
        .map(|c| match &c.instrument {
            Instrument::Sampler(p) => p.path.as_ref().map(|p| Arc::new(Sample::load(p).unwrap())),
            Instrument::Synth(_) | Instrument::Bass(_) | Instrument::Plugin(_) => None,
        })
        .collect();
    assert!(
        samples.iter().filter(|s| s.is_some()).count() >= 4,
        "drum samples were not found"
    );
    let audio =
        fader_engine::render_offline(Snapshot::new(project, samples), 48_000, false, 0, 1.0);
    let peak = audio.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    assert!(peak > 0.2 && peak <= 1.0, "peak was {peak}");
    let out = std::env::temp_dir().join("fader-starter.wav");
    write_wav(&out, &audio, 48_000).unwrap();
    assert!(Sample::load(&out).unwrap().frames() > 48_000);
    let _ = std::fs::remove_file(out);
}

#[test]
fn read_project_reports_a_missing_file() {
    assert!(read_project(Path::new("/no/such/song.fader")).is_err());
}
