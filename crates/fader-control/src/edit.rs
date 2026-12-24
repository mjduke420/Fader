//! Applies controller requests to a project. Every edit works on a copy and
//! returns the new project, so the app can undo it like any other change.

use crate::describe::describe;
use crate::protocol::{NewInstrument, NoteSpec, Op};
use fader_core::{
    library, presets, Channel, MixTrack, Note, Pattern, Project, MAX_BPM, MAX_CHANNELS, MAX_CLIPS,
    MAX_NOTES_PER_CHANNEL, MAX_PATTERN_BARS, MIN_BPM, PLAYLIST_TRACKS, STEPS_PER_BAR,
    TICKS_PER_STEP,
};
use fader_engine::kit;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Start or stop playback; the app does this, not the project.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Transport {
    Play { song: bool },
    Stop,
}

/// What a request did.
#[derive(Debug, PartialEq)]
pub struct Outcome {
    /// The edited project, if the request changed it.
    pub project: Option<Project>,
    pub transport: Option<Transport>,
    pub result: Value,
}

impl Outcome {
    fn read(result: Value) -> Self {
        Self {
            project: None,
            transport: None,
            result,
        }
    }

    fn edited(mut project: Project, result: Value) -> Self {
        project.sanitize();
        Self {
            project: Some(project),
            transport: None,
            result,
        }
    }

    fn transport(transport: Transport) -> Self {
        Self {
            project: None,
            transport: Some(transport),
            result: json!({ "done": true }),
        }
    }
}

/// Carries out `op` against `project`; `library` is where samples live.
pub fn apply(project: &Project, op: &Op, library: &[PathBuf]) -> Result<Outcome, String> {
    let mut p = project.clone();
    match op {
        Op::GetProject => Ok(Outcome::read(describe(project))),
        Op::ListSounds { query } => Ok(Outcome::read(list_sounds(library, query.as_deref()))),
        Op::SetTempo { bpm } => {
            if !(MIN_BPM..=MAX_BPM).contains(bpm) {
                return Err(format!("tempo must be {MIN_BPM} to {MAX_BPM} bpm"));
            }
            p.bpm = *bpm;
            Ok(Outcome::edited(p, json!({ "bpm": bpm })))
        }
        Op::AddChannel {
            name,
            instrument,
            mixer_track,
        } => {
            if p.channels.len() >= MAX_CHANNELS {
                return Err(format!("the rack is full ({MAX_CHANNELS} channels)"));
            }
            let mut channel = new_channel(name, instrument, library)?;
            if let Some(track) = *mixer_track {
                check_index("mixer track", track, p.mixer.len())?;
                channel.mixer_track = track;
            }
            let index = p.add_channel(channel);
            Ok(Outcome::edited(p, json!({ "channel": index })))
        }
        Op::RemoveChannel { channel } => {
            check_index("channel", *channel, p.channels.len())?;
            p.remove_channel(*channel);
            Ok(Outcome::edited(p, json!({ "removed": channel })))
        }
        Op::SetSteps {
            pattern,
            channel,
            steps,
            velocity,
        } => {
            let notes: Vec<NoteSpec> = steps
                .iter()
                .map(|&step| NoteSpec {
                    step: step as f32,
                    length: 1.0,
                    pitch: fader_core::ROOT_NOTE,
                    velocity: velocity.unwrap_or(100),
                    slide: false,
                })
                .collect();
            set_notes(&mut p, *pattern, *channel, &notes)?;
            Ok(Outcome::edited(p, json!({ "steps": steps.len() })))
        }
        Op::SetNotes {
            pattern,
            channel,
            notes,
        } => {
            set_notes(&mut p, *pattern, *channel, notes)?;
            Ok(Outcome::edited(p, json!({ "notes": notes.len() })))
        }
        Op::UpdateChannel { channel, changes } => {
            check_index("channel", *channel, p.channels.len())?;
            p.channels[*channel] = patched(&p.channels[*channel], changes)?;
            // Report what was kept after out-of-range values were clamped.
            p.sanitize();
            let after = crate::describe::channel(&p.channels[*channel]);
            Ok(Outcome::edited(p, after))
        }
        Op::UpdateMixerTrack { track, changes } => {
            check_index("mixer track", *track, p.mixer.len())?;
            let updated: MixTrack = patched(&p.mixer[*track], changes)?;
            let output = updated.output;
            p.mixer[*track] = MixTrack {
                output: p.mixer[*track].output,
                ..updated
            };
            if output != p.mixer[*track].output && !p.route_track(*track, output) {
                return Err(format!("track {track} cannot play into track {output}"));
            }
            p.sanitize();
            let after = serde_json::to_value(&p.mixer[*track]).map_err(|e| e.to_string())?;
            Ok(Outcome::edited(p, after))
        }
        Op::AddPattern { name } => {
            let index = p.add_pattern();
            if let Some(name) = name {
                p.patterns[index].name = name.clone();
            }
            Ok(Outcome::edited(p, json!({ "pattern": index })))
        }
        Op::SetPatternBars { pattern, bars } => {
            check_index("pattern", *pattern, p.patterns.len())?;
            if !(1..=MAX_PATTERN_BARS).contains(bars) {
                return Err(format!("a pattern is 1 to {MAX_PATTERN_BARS} bars long"));
            }
            p.patterns[*pattern].bars = *bars;
            Ok(Outcome::edited(p, json!({ "bars": bars })))
        }
        Op::SetSwing { pattern, swing } => {
            check_index("pattern", *pattern, p.patterns.len())?;
            if !(0.0..=1.0).contains(swing) {
                return Err("swing is 0 (straight) to 1 (half a step late)".into());
            }
            p.patterns[*pattern].swing = *swing;
            Ok(Outcome::edited(p, json!({ "swing": swing })))
        }
        Op::SetKey { root, scale, lock } => {
            if *root > 11 {
                return Err("root is 0 (C) to 11 (B)".into());
            }
            p.key = fader_core::SongKey {
                root: *root,
                scale: *scale,
            };
            p.key_lock = lock.unwrap_or(p.key_lock);
            Ok(Outcome::edited(p, json!({ "key": p_key(*root, *scale) })))
        }
        Op::Arrange { clips } => {
            if clips.len() > MAX_CLIPS {
                return Err(format!("a song holds at most {MAX_CLIPS} clips"));
            }
            for clip in clips {
                if clip.bar >= 10_000 {
                    return Err("clips go at bars 0 to 9999".into());
                }
                check_index("pattern", clip.pattern, p.patterns.len())?;
                check_index("playlist track", clip.track, PLAYLIST_TRACKS)?;
            }
            p.clips = clips.clone();
            Ok(Outcome::edited(p, json!({ "clips": clips.len() })))
        }
        Op::Play { song } => Ok(Outcome::transport(Transport::Play { song: *song })),
        Op::Stop => Ok(Outcome::transport(Transport::Stop)),
    }
}

fn p_key(root: u8, scale: fader_core::singing::Scale) -> String {
    let name = fader_core::singing::KEY_NAMES[usize::from(root % 12)];
    format!("{name} {}", scale.label())
}

fn check_index(what: &str, index: usize, count: usize) -> Result<(), String> {
    if index < count {
        Ok(())
    } else {
        Err(format!("there is no {what} {index} (there are {count})"))
    }
}

/// A preset's channel under the name asked for, or what there is to pick.
fn named(
    name: &str,
    channel: Option<Channel>,
    presets: impl Iterator<Item = &'static str>,
) -> Result<Channel, String> {
    let mut channel = channel.ok_or_else(|| {
        let presets: Vec<_> = presets.collect();
        format!("no such preset; there are {}", presets.join(", "))
    })?;
    channel.name = name.into();
    Ok(channel)
}

fn new_channel(
    name: &str,
    instrument: &NewInstrument,
    library: &[PathBuf],
) -> Result<Channel, String> {
    Ok(match instrument {
        NewInstrument::Synth { preset: None } => Channel::synth(name),
        NewInstrument::Bass { preset: None } => Channel::bass(name),
        NewInstrument::Synth {
            preset: Some(preset),
        } => {
            let names = presets::synth_presets().into_iter().map(|p| p.0);
            named(name, presets::synth_channel(preset), names)?
        }
        NewInstrument::Bass {
            preset: Some(preset),
        } => {
            let names = presets::bass_presets().into_iter().map(|p| p.0);
            named(name, presets::bass_channel(preset), names)?
        }
        NewInstrument::Sampler { sound, path } => {
            let path = match (sound, path) {
                (Some(sound), _) => kit_path(sound, library)?,
                (None, Some(path)) if path.is_file() => path.clone(),
                (None, Some(path)) => return Err(format!("no audio file at {}", path.display())),
                (None, None) => return Err("give a sampler a `sound` or a `path`".into()),
            };
            sampler_channel(name, &path)
        }
    })
}

/// A sampler channel; Fader's own instruments play pitched and held.
pub fn sampler_channel(name: &str, path: &Path) -> Channel {
    let mut channel = Channel::sampler(name, Some(path.to_path_buf()));
    if let (Some(root), fader_core::Instrument::Sampler(params)) =
        (kit::instrument_root(path), &mut channel.instrument)
    {
        params.root = root;
        params.one_shot = false;
    }
    if let (Some(bpm), fader_core::Instrument::Sampler(params)) =
        (kit::effect_bpm(path), &mut channel.instrument)
    {
        params.follow_bpm = bpm;
    }
    channel
}

fn kit_path(sound: &str, library: &[PathBuf]) -> Result<PathBuf, String> {
    let kit_sound = kit::sounds()
        .find(|s| s.name.eq_ignore_ascii_case(sound))
        .ok_or_else(|| format!("there is no sound called {sound:?}; list_sounds shows them"))?;
    library
        .iter()
        .map(|root| kit_sound.path_in(root))
        .find(|path| path.is_file())
        .ok_or_else(|| format!("{} is not in the sample library yet", kit_sound.name))
}

fn list_sounds(library: &[PathBuf], query: Option<&str>) -> Value {
    let kit: Vec<Value> = kit::sounds()
        .map(|s| {
            json!({
                "name": s.name,
                "kind": match s.folder {
                    kit::INSTRUMENTS_FOLDER => "instrument",
                    kit::EFFECTS_FOLDER => "effect",
                    _ => "drum",
                },
                "root_note": s.root,
            })
        })
        .collect();
    let files: Vec<String> = query
        .map(|q| library::search(library, q, 50))
        .unwrap_or_default()
        .iter()
        .map(|p| p.display().to_string())
        .collect();
    json!({ "kit": kit, "library_matches": files })
}

/// Replaces every note of one channel in one pattern, lengthening the
/// pattern if the notes run past its end.
fn set_notes(
    p: &mut Project,
    pattern: usize,
    channel: usize,
    notes: &[NoteSpec],
) -> Result<(), String> {
    check_index("pattern", pattern, p.patterns.len())?;
    check_index("channel", channel, p.channels.len())?;
    if notes.len() > MAX_NOTES_PER_CHANNEL {
        return Err(format!("at most {MAX_NOTES_PER_CHANNEL} notes per channel"));
    }
    let max_steps = (MAX_PATTERN_BARS * STEPS_PER_BAR) as f32;
    let mut built = Vec::with_capacity(notes.len());
    for n in notes {
        if !(0.0..max_steps).contains(&n.step) || !n.length.is_finite() || n.length <= 0.0 {
            return Err(format!(
                "a note's step must be 0 to {} and its length above 0",
                max_steps - 1.0
            ));
        }
        if n.pitch > 127 || n.velocity == 0 || n.velocity > 127 {
            return Err("pitch is 0 to 127 and velocity 1 to 127".into());
        }
        built.push(Note {
            start: (n.step * TICKS_PER_STEP as f32).round() as u32,
            len: ((n.length * TICKS_PER_STEP as f32).round() as u32).max(1),
            pitch: n.pitch,
            vel: n.velocity,
            pan: 0.0,
            slide: n.slide,
        });
    }
    // In time order, so a mono bass glides from each note to the next.
    built.sort_by_key(|n| n.start);
    let last_step = notes.iter().map(|n| n.step).fold(0.0f32, f32::max);
    let bars_needed = (last_step / STEPS_PER_BAR as f32).floor() as u32 + 1;
    let target: &mut Pattern = &mut p.patterns[pattern];
    target.bars = target.bars.max(bars_needed).min(MAX_PATTERN_BARS);
    *target.notes_mut(channel) = built;
    Ok(())
}

/// `value` with `changes` merged in (JSON merge patch, RFC 7396), read back
/// as the same type so a bad field name or value is caught.
fn patched<T: Serialize + DeserializeOwned>(value: &T, changes: &Value) -> Result<T, String> {
    if !changes.is_object() {
        return Err("`changes` must be an object of the fields to change".into());
    }
    let mut merged = serde_json::to_value(value).map_err(|e| e.to_string())?;
    merge(&mut merged, changes);
    serde_json::from_value(merged).map_err(|e| format!("those changes do not fit: {e}"))
}

fn merge(target: &mut Value, patch: &Value) {
    match (target, patch) {
        (Value::Object(target), Value::Object(patch)) => {
            for (key, value) in patch {
                if value.is_null() {
                    target.remove(key);
                } else {
                    merge(target.entry(key.clone()).or_insert(Value::Null), value);
                }
            }
        }
        (target, patch) => *target = patch.clone(),
    }
}

#[cfg(test)]
#[path = "edit_tests.rs"]
mod tests;
