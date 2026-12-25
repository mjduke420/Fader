//! `fader-render`: renders a saved project to audio without opening the window,
//! with the same engine and settings as the app's Export.
//!
//! ```text
//! fader-render song.fader song.wav      the whole song (SONG mode), WAV or FLAC by extension
//! fader-render --defaults               JSON of a new project and of each kind of channel
//! ```
//!
//! Samples are found the way the app finds them: at their stored path, or by
//! the tail of that path under `~/Fader/Library`.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use fader_core::library::resolve_sample;
use fader_core::{stretch_for, Channel, Instrument, Project, PPQ};
use fader_engine::{render_offline, write_flac, write_wav, Sample, Snapshot};

const RATE: u32 = 44_100;
const TAIL_SECONDS: f32 = 2.0;
const MAX_SECONDS: f64 = 30.0 * 60.0;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.as_slice() {
        [flag] if flag == "--defaults" => defaults(),
        [input, output] => render(Path::new(input), Path::new(output)),
        _ => Err(
            "usage: fader-render <project.fader> <out.wav|out.flac>  |  fader-render --defaults"
                .into(),
        ),
    };
    match result {
        Ok(message) => {
            println!("{message}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("fader-render: {e}");
            ExitCode::FAILURE
        }
    }
}

fn defaults() -> Result<String, String> {
    let value = serde_json::json!({
        "project": Project::new(),
        "sampler": Channel::sampler("Sampler", None),
        "synth": Channel::synth("Synth"),
        "bass": Channel::bass("Bass"),
    });
    serde_json::to_string_pretty(&value).map_err(|e| e.to_string())
}

fn render(input: &Path, output: &Path) -> Result<String, String> {
    let text = std::fs::read_to_string(input)
        .map_err(|e| format!("could not read {}: {e}", input.display()))?;
    let project = Project::from_json(&text)?;
    let seconds =
        f64::from(project.song_ticks()) * 60.0 / (f64::from(project.bpm) * f64::from(PPQ));
    if seconds <= 0.0 {
        return Err("the playlist is empty: nothing to render in song mode".into());
    }
    if seconds > MAX_SECONDS {
        return Err("the song is longer than 30 minutes".into());
    }
    let roots = library_roots();
    let mut samples = Vec::with_capacity(project.channels.len());
    for channel in &project.channels {
        samples.push(match &channel.instrument {
            Instrument::Sampler(params) => match &params.path {
                Some(path) => {
                    let sample = load(path, &roots, &format!("channel {:?}", channel.name))?;
                    let stretch = stretch_for(params.follow_bpm, params.tune, project.bpm);
                    Some(if params.follow_bpm > 0.0 {
                        Arc::new(sample.stretched(stretch))
                    } else {
                        sample
                    })
                }
                None => None,
            },
            Instrument::Synth(_) | Instrument::Bass(_) => None,
            Instrument::Plugin(plugin) => {
                return Err(format!(
                    "channel {:?} is played by the plugin {:?}, which only the Fader app can \
                     load: use File > Export there",
                    channel.name, plugin.name
                ))
            }
        });
    }
    let mut recordings = Vec::with_capacity(project.audio.len());
    for clip in &project.audio {
        let sample = load(&clip.path, &roots, &format!("audio clip {:?}", clip.name))?;
        let stretch = stretch_for(clip.follow_bpm, clip.tune, project.bpm);
        recordings.push(Some(Arc::new(sample.stretched(stretch))));
    }
    let snapshot = Snapshot::new(project, samples).with_audio(recordings);
    let audio = render_offline(snapshot, RATE, true, 0, TAIL_SECONDS);
    let flac = output
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("flac"));
    if flac {
        write_flac(output, &audio, RATE)?;
    } else {
        write_wav(output, &audio, RATE)?;
    }
    let peak = audio.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    Ok(format!(
        "rendered {} -> {} ({:.1} s + {TAIL_SECONDS} s tail, peak {:.2})",
        input.display(),
        output.display(),
        seconds,
        peak
    ))
}

fn load(path: &Path, roots: &[PathBuf], what: &str) -> Result<Arc<Sample>, String> {
    let found = resolve_sample(path, roots)
        .ok_or_else(|| format!("{what}: sample {} not found", path.display()))?;
    Sample::load(&found).map(Arc::new)
}

fn library_roots() -> Vec<PathBuf> {
    std::env::var_os("HOME")
        .map(|home| PathBuf::from(home).join("Fader").join("Library"))
        .into_iter()
        .collect()
}
