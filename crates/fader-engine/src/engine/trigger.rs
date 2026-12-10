//! Starting the notes of a pattern that fall inside a stretch of time.

use crate::voice::{NoteStart, Voice};
use fader_core::{Note, Project};

/// A stretch of a pattern to play: `from..to` in the pattern's ticks, with
/// `offset` frames between the start of the block and `from`.
#[derive(Clone, Copy)]
pub struct Span {
    pub from: f64,
    pub to: f64,
    pub offset: f64,
    pub ticks_per_frame: f64,
}

impl Span {
    /// Frames from the start of the block to a note's start.
    fn delay(&self, note: &Note) -> u32 {
        (self.offset + (note.start as f64 - self.from) / self.ticks_per_frame).round() as u32
    }

    fn frames(&self, note: &Note) -> u32 {
        (note.len as f64 / self.ticks_per_frame) as u32
    }
}

/// Starts the notes of `pattern` that begin inside `span`, on every channel
/// or on `only` one. Muted channels stay silent.
pub fn trigger(
    project: &Project,
    voices: &mut [Voice],
    age: &mut u64,
    pattern: usize,
    only: Option<usize>,
    span: Span,
) {
    let Some(pattern) = project.patterns.get(pattern) else {
        return;
    };
    for (channel, notes) in pattern.notes.iter().enumerate() {
        if only.is_some_and(|only| only != channel) {
            continue;
        }
        if project.channels.get(channel).is_none_or(|c| c.mute) {
            continue;
        }
        let due = |n: &&Note| (span.from..span.to).contains(&(n.start as f64));
        for n in notes.iter().filter(due).filter(|n| !n.slide) {
            let note = NoteStart {
                channel,
                pitch: n.pitch,
                src: n.pitch,
                vel: n.vel,
                pan: n.pan,
                delay: span.delay(n),
                hold: Some(span.frames(n)),
                live: false,
            };
            start_voice(voices, age, &note);
        }
        // Slide notes come second, so they catch notes that start with them.
        for n in notes.iter().filter(due).filter(|n| n.slide) {
            // The newest held note goes to the slide note's pitch and the
            // others move as far, so a chord keeps its shape.
            let held = |v: &Voice| v.active && !v.live && !v.released && v.channel == channel;
            let newest = voices.iter().filter(|v| held(v)).max_by_key(|v| v.age);
            let Some(from_pitch) = newest.map(|v| v.pitch) else {
                continue;
            };
            let semitones = f32::from(n.pitch) - f32::from(from_pitch);
            for voice in voices.iter_mut().filter(|v| held(v)) {
                voice.slide_by(semitones, span.delay(n), span.frames(n));
            }
        }
    }
}

/// Starts a note on a free voice, stealing the oldest when all are busy.
pub fn start_voice(voices: &mut [Voice], age: &mut u64, note: &NoteStart) {
    *age += 1;
    let slot = voices.iter().position(|v| !v.active).or_else(|| {
        voices
            .iter()
            .enumerate()
            .min_by_key(|(_, v)| v.age)
            .map(|(index, _)| index)
    });
    if let Some(slot) = slot {
        voices[slot].start(note, *age);
    }
}
