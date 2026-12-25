//! What travels between a controller (the MCP server) and the running app:
//! one JSON request per line, one JSON response per line.

use fader_core::Clip;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

/// The most bytes one request line may hold.
pub const MAX_REQUEST_BYTES: usize = 1 << 20;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Request {
    /// The secret from the app's control file; proves the caller can read
    /// the user's files.
    pub token: String,
    #[serde(flatten)]
    pub op: Op,
}

/// Something a controller asks the app to do. Step numbers count
/// sixteenth notes from the start of the pattern, starting at 0.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    GetProject,
    ListSounds {
        #[serde(default)]
        query: Option<String>,
    },
    SetTempo {
        bpm: f32,
    },
    AddChannel {
        name: String,
        instrument: NewInstrument,
        #[serde(default)]
        mixer_track: Option<usize>,
    },
    RemoveChannel {
        channel: usize,
    },
    SetSteps {
        pattern: usize,
        channel: usize,
        steps: Vec<u32>,
        #[serde(default)]
        velocity: Option<u8>,
    },
    SetNotes {
        pattern: usize,
        channel: usize,
        notes: Vec<NoteSpec>,
    },
    UpdateChannel {
        channel: usize,
        changes: Value,
    },
    UpdateMixerTrack {
        track: usize,
        changes: Value,
    },
    AddPattern {
        #[serde(default)]
        name: Option<String>,
    },
    SetPatternBars {
        pattern: usize,
        bars: u32,
    },
    /// How far every second 16th of a pattern is pushed late, 0 to 1.
    SetSwing {
        pattern: usize,
        swing: f32,
    },
    /// The key the song is written in; it does not move notes.
    SetKey {
        root: u8,
        scale: fader_core::singing::Scale,
        /// Whether new notes keep to it; left as it is when not given.
        #[serde(default)]
        lock: Option<bool>,
    },
    Arrange {
        clips: Vec<Clip>,
    },
    Play {
        #[serde(default)]
        song: bool,
    },
    Stop,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NewInstrument {
    /// One of Fader's own sounds by name, or any audio file by path.
    Sampler {
        #[serde(default)]
        sound: Option<String>,
        #[serde(default)]
        path: Option<PathBuf>,
    },
    /// `preset` is a sound from `fader_core::presets`.
    Synth {
        #[serde(default)]
        preset: Option<String>,
    },
    Bass {
        #[serde(default)]
        preset: Option<String>,
    },
}

fn default_length() -> f32 {
    1.0
}

fn default_velocity() -> u8 {
    100
}

/// A note in steps (sixteenths); fractions allow off-grid timing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoteSpec {
    pub step: f32,
    #[serde(default = "default_length")]
    pub length: f32,
    /// MIDI note number; 60 is middle C.
    pub pitch: u8,
    #[serde(default = "default_velocity")]
    pub velocity: u8,
    #[serde(default)]
    pub slide: bool,
}

/// The reply to every request: `result` on success, `error` on failure.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub ok: bool,
    #[serde(default)]
    pub result: Value,
    #[serde(default)]
    pub error: Option<String>,
}

impl Response {
    pub fn success(result: Value) -> Self {
        Self {
            ok: true,
            result,
            error: None,
        }
    }

    pub fn failure(error: impl Into<String>) -> Self {
        Self {
            ok: false,
            result: Value::Null,
            error: Some(error.into()),
        }
    }

    pub fn into_result(self) -> Result<Value, String> {
        if self.ok {
            Ok(self.result)
        } else {
            Err(self.error.unwrap_or_else(|| "the request failed".into()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_read_as_flat_json() {
        let text = r#"{"token":"t","op":"set_steps","pattern":0,"channel":1,"steps":[0,4]}"#;
        let request: Request = serde_json::from_str(text).expect("parses");
        assert_eq!(request.token, "t");
        assert_eq!(
            request.op,
            Op::SetSteps {
                pattern: 0,
                channel: 1,
                steps: vec![0, 4],
                velocity: None
            }
        );
    }

    #[test]
    fn notes_default_to_one_step_at_velocity_100() {
        let note: NoteSpec = serde_json::from_str(r#"{"step":2,"pitch":36}"#).expect("parses");
        assert_eq!((note.length, note.velocity, note.slide), (1.0, 100, false));
    }

    #[test]
    fn a_misspelt_note_field_is_refused_rather_than_ignored() {
        assert!(serde_json::from_str::<NoteSpec>(r#"{"step":2,"pitch":36,"vel":90}"#).is_err());
    }

    #[test]
    fn failures_carry_their_message() {
        assert_eq!(
            Response::failure("no such channel").into_result(),
            Err("no such channel".to_string())
        );
    }
}
