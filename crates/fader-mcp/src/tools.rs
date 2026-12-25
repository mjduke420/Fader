//! The tools the MCP server offers. Each tool's name is a control `op`, and
//! its arguments are that op's fields, so a call maps straight onto `Op`.

use serde_json::{json, Value};

fn tool(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": {
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false,
        },
    })
}

const INDEX: &str = "integer";

fn note_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "step": {"type": "number", "description": "Start in sixteenth notes from 0 (16 per bar); fractions are off-grid."},
            "length": {"type": "number", "description": "Length in sixteenths, default 1."},
            "pitch": {"type": "integer", "minimum": 0, "maximum": 127, "description": "MIDI note: 60 = middle C, 36 = C2."},
            "velocity": {"type": "integer", "minimum": 1, "maximum": 127, "description": "Default 100."},
            "slide": {"type": "boolean", "description": "Glide the notes already playing to this pitch instead of sounding a new note."},
        },
        "required": ["step", "pitch"],
        "additionalProperties": false,
    })
}

pub fn list() -> Value {
    json!([
        tool(
            "get_project",
            "Read the whole project: tempo, channels with every instrument setting, patterns with their notes, mixer tracks with every effect setting, and the playlist. Read this before changing things; field names here are the ones to use in update_channel and update_mixer_track.",
            json!({}),
            &[],
        ),
        tool(
            "list_sounds",
            "List Fader's own drum and instrument sounds (for add_channel), and optionally search the sample library for files.",
            json!({"query": {"type": "string", "description": "Words to look for in sample file names."}}),
            &[],
        ),
        tool(
            "set_tempo",
            "Set the tempo in beats per minute (40 to 300).",
            json!({"bpm": {"type": "number"}}),
            &["bpm"],
        ),
        tool(
            "add_channel",
            "Add a channel to the channel rack. Instruments: a sampler playing one of Fader's sounds (`sound`, see list_sounds) or an audio file (`path`); `synth` (a three-oscillator subtractive synth); or `bass` (a mono bass synth with glide, filter envelope, sub, reese detune and drive). `preset` starts a bass from 808, Reese, Wobble or Acid, or a synth from Supersaw, Pluck, Soft pad or Gated. Returns the new channel's index.",
            json!({
                "name": {"type": "string"},
                "instrument": {
                    "type": "object",
                    "properties": {
                        "kind": {"type": "string", "enum": ["sampler", "synth", "bass"]},
                        "sound": {"type": "string"},
                        "path": {"type": "string"},
                        "preset": {"type": "string"},
                    },
                    "required": ["kind"],
                },
                "mixer_track": {"type": INDEX, "description": "Mixer insert to play through (0 is master)."},
            }),
            &["name", "instrument"],
        ),
        tool(
            "remove_channel",
            "Remove a channel and its notes.",
            json!({"channel": {"type": INDEX}}),
            &["channel"],
        ),
        tool(
            "set_steps",
            "Program a drum-style step pattern: replaces all notes of one channel in one pattern with one-step hits at the given steps (0-15 is the first bar, 16-31 the second...). The pattern grows if the steps need more bars.",
            json!({
                "pattern": {"type": INDEX},
                "channel": {"type": INDEX},
                "steps": {"type": "array", "items": {"type": "integer", "minimum": 0}},
                "velocity": {"type": "integer", "minimum": 1, "maximum": 127},
            }),
            &["pattern", "channel", "steps"],
        ),
        tool(
            "set_notes",
            "Write a melody, bassline or chords: replaces all notes of one channel in one pattern. Overlapping notes on a bass channel glide into each other.",
            json!({
                "pattern": {"type": INDEX},
                "channel": {"type": INDEX},
                "notes": {"type": "array", "items": note_schema()},
            }),
            &["pattern", "channel", "notes"],
        ),
        tool(
            "update_channel",
            "Change a channel's settings with a partial object of just the fields to change, in the shape get_project shows. Examples: {\"volume\": 0.6, \"pan\": -0.2, \"mute\": false, \"mixer_track\": 3}; bass synth: {\"instrument\": {\"Bass\": {\"cutoff\": 400, \"resonance\": 0.6, \"glide\": 0.1, \"reese\": 0.7}}}; synth: {\"instrument\": {\"Synth\": {\"cutoff\": 1200}}}; synth and bass also have filter (Low, High, Band, Notch), unison (voices 1-7, detune cents, spread 0-1); all three have mods: lfo1 and lfo2 (shape, target Cutoff/Pitch/Volume/Pan, depth 0-1, sync, division 0 (4 bars) to 12 (1/32) with 5 = 1/4, 8 = 1/8 and 10 = 1/16, hz when not synced) and pitch_env (amount semitones, time seconds), e.g. {\"instrument\": {\"Bass\": {\"mods\": {\"lfo1\": {\"depth\": 0.6, \"division\": 8}}}}}; sampler: tune (semitones, fractions allowed), start (0-1), reverse, attack/decay/release (seconds; decay 0 plays the sample whole), cut (cut group 1-8, 0 none: open and closed hats in one group), mono and glide (808 slides with overlapping notes), follow_bpm (the tempo a loop was made at, to stretch it to the song; 0 off), e.g. {\"instrument\": {\"Sampler\": {\"tune\": -2, \"mono\": true, \"glide\": 0.08, \"cut\": 1}}}. Any channel has arp (arpeggiator for its chords: on, mode Up/Down/UpDown/Random, rate in ticks with 24 = 1/16 and 48 = 1/8, octaves 1-4, gate 0.1-1), e.g. {\"arp\": {\"on\": true, \"octaves\": 2}}. Hat rolls: set_notes with fractional steps and short lengths.",
            json!({
                "channel": {"type": INDEX},
                "changes": {"type": "object"},
            }),
            &["channel", "changes"],
        ),
        tool(
            "update_mixer_track",
            "Change a mixer track's volume, pan, mute, name, output or effects with a partial object. Effects under `fx`: amp (guitar amp: on, gate dB, boost, gain 0-1, bass/mid/treble dB, presence, cab, level dB), eq, crush (bitcrusher: on, bits 1-16, rate Hz, mix), filter (kind Low/High/Band/Notch, cutoff, resonance), saturate (kind Warm/Hard/Fold, drive_db 0-36, level_db, mix), ott (three-band upward and downward compression: depth 0-1, time, low_db/mid_db/high_db), delay (steps, feedback, mix), reverb (size, damp, mix), duck (side-chain pump: on, source = the kick's channel index or null for every beat, depth 0-1, release seconds, shape 0-1), limiter (on, gain_db 0-24, ceiling_db -12-0, release seconds; on the master by default). Example: {\"fx\": {\"reverb\": {\"on\": true, \"mix\": 0.3}, \"crush\": {\"on\": true, \"bits\": 8}}}.",
            json!({
                "track": {"type": INDEX, "description": "0 is the master."},
                "changes": {"type": "object"},
            }),
            &["track", "changes"],
        ),
        tool(
            "add_pattern",
            "Add an empty pattern and return its index.",
            json!({"name": {"type": "string"}}),
            &[],
        ),
        tool(
            "set_pattern_bars",
            "Set how many bars (1-8) a pattern loops over.",
            json!({"pattern": {"type": INDEX}, "bars": {"type": "integer", "minimum": 1, "maximum": 8}}),
            &["pattern", "bars"],
        ),
        tool(
            "set_swing",
            "Swing a pattern: push every second 16th late. 0 is straight, about 0.5 a light shuffle, 0.66 a triplet feel, 1 the most (half a step).",
            json!({"pattern": {"type": INDEX}, "swing": {"type": "number", "minimum": 0, "maximum": 1}}),
            &["pattern", "swing"],
        ),
        tool(
            "set_key",
            "Set the key the song is written in, which the piano roll shows and keeps new notes to. It does not move notes already there.",
            json!({
                "root": {"type": "integer", "minimum": 0, "maximum": 11, "description": "0 = C, 1 = C#, up to 11 = B."},
                "scale": {"type": "string", "enum": ["Chromatic", "Major", "Minor", "HarmonicMinor", "MajorPentatonic", "MinorPentatonic", "Blues"]},
                "lock": {"type": "boolean", "description": "Keep notes painted or played live, and the vocoder, in the key."},
            }),
            &["root", "scale"],
        ),
        tool(
            "arrange",
            "Replace the song arrangement: place patterns on playlist tracks (0-11) at bar positions. Play with song=true to hear it.",
            json!({
                "clips": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "pattern": {"type": INDEX},
                            "track": {"type": INDEX},
                            "bar": {"type": "integer", "minimum": 0},
                        },
                        "required": ["pattern", "track", "bar"],
                    },
                },
            }),
            &["clips"],
        ),
        tool(
            "play",
            "Start playback: the selected pattern looping, or the whole song arrangement with song=true.",
            json!({"song": {"type": "boolean"}}),
            &[],
        ),
        tool("stop", "Stop playback.", json!({}), &[]),
    ])
}
