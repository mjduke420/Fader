//! The project as an AI assistant reads it: every setting by its real field
//! name (so it can be changed with a merge patch), and notes in steps.

use fader_core::{Channel, Project, TICKS_PER_STEP};
use serde_json::{json, Map, Value};

fn steps(ticks: u32) -> f32 {
    ticks as f32 / TICKS_PER_STEP as f32
}

fn with_index(index: usize, value: Value) -> Value {
    let mut map = Map::new();
    map.insert("index".into(), json!(index));
    if let Value::Object(fields) = value {
        map.extend(fields);
    }
    Value::Object(map)
}

/// A channel's settings, without a plugin's saved ones: they are long, and
/// mean nothing to anyone but the plugin.
pub fn channel(channel: &Channel) -> Value {
    let mut value = serde_json::to_value(channel).unwrap_or(Value::Null);
    if let Some(Value::Object(plugin)) = value.pointer_mut("/instrument/Plugin") {
        plugin.remove("state");
    }
    value
}

pub fn describe(project: &Project) -> Value {
    let channels: Vec<Value> = project
        .channels
        .iter()
        .enumerate()
        .map(|(i, c)| with_index(i, channel(c)))
        .collect();
    let mixer: Vec<Value> = project
        .mixer
        .iter()
        .enumerate()
        .map(|(i, t)| with_index(i, serde_json::to_value(t).unwrap_or(Value::Null)))
        .collect();
    let patterns: Vec<Value> = project
        .patterns
        .iter()
        .enumerate()
        .map(|(i, pattern)| {
            let notes: Map<String, Value> = pattern
                .notes
                .iter()
                .enumerate()
                .filter(|(_, notes)| !notes.is_empty())
                .map(|(channel, notes)| {
                    let notes: Vec<Value> = notes
                        .iter()
                        .map(|n| {
                            json!({
                                "step": steps(n.start),
                                "length": steps(n.len),
                                "pitch": n.pitch,
                                "velocity": n.vel,
                                "slide": n.slide,
                            })
                        })
                        .collect();
                    (channel.to_string(), Value::Array(notes))
                })
                .collect();
            json!({
                "index": i,
                "name": pattern.name,
                "bars": pattern.bars,
                "notes_by_channel": notes,
            })
        })
        .collect();
    json!({
        "bpm": project.bpm,
        "channels": channels,
        "patterns": patterns,
        "mixer": mixer,
        "key": project.key,
        "key_lock": project.key_lock,
        "clips": project.clips,
        "audio_clips": project.audio,
        "guide": "Steps are sixteenth notes from 0; a bar has 16. Pitch is a MIDI note \
                  (60 = middle C, 36 = C2). Drum steps play at pitch 60. Mixer track 0 is \
                  the master. Change any setting shown here with update_channel or \
                  update_mixer_track, passing only the fields to change.",
    })
}
