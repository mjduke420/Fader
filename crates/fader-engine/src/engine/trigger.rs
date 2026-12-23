//! Starting the notes of a pattern that fall inside a stretch of time.

use crate::voice::{NoteStart, Voice};
use fader_core::groove::swung;
use fader_core::{Instrument, Note, Project};

/// A stretch of a pattern to play: `from..to` in the pattern's ticks, with
/// `offset` frames between the start of the block and `from`.
#[derive(Clone, Copy)]
pub struct Span {
    pub from: f64,
    pub to: f64,
    pub offset: f64,
    pub ticks_per_frame: f64,
    /// Frames per second, for glide times.
    pub rate: f32,
}

impl Span {
    /// Frames from the start of the block to a tick of the pattern.
    fn delay(&self, at: f64) -> u32 {
        (self.offset + (at - self.from) / self.ticks_per_frame).round() as u32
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
    deck: Option<u8>,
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
        // Notes sound where swing puts them, which is never outside the
        // pattern, so the loop still wraps at its end.
        let at = |n: &Note| swung(n.start, pattern.swing);
        let due = |n: &&Note| (span.from..span.to).contains(&at(n));
        for n in notes.iter().filter(due).filter(|n| !n.slide) {
            let note = NoteStart {
                deck,
                channel,
                pitch: n.pitch,
                src: n.pitch,
                vel: n.vel,
                pan: n.pan,
                delay: span.delay(at(n)),
                hold: Some(span.frames(n)),
                live: false,
            };
            play_note(project, voices, age, &note, span.rate);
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
                voice.slide_by(semitones, span.delay(at(n)), span.frames(n));
            }
        }
    }
}

/// For a mono channel (the bass synth, or a mono sampler with glide), how
/// many frames a glide between overlapping notes takes; `None` for
/// channels whose notes each start afresh.
pub fn mono_glide(project: &Project, channel: usize, rate: f32) -> Option<u32> {
    match &project.channels.get(channel)?.instrument {
        Instrument::Bass(bass) => Some((bass.glide * rate) as u32),
        Instrument::Sampler(s) if s.mono && s.glide > 0.0 => Some((s.glide * rate) as u32),
        Instrument::Sampler(_) | Instrument::Synth(_) | Instrument::Plugin(_) => None,
    }
}

/// Plays a note on a channel of the project: glides a mono channel's held
/// note to it, or stops what it cuts (its cut group, or its own channel's
/// last note when mono) and starts a fresh voice.
pub fn play_note(
    project: &Project,
    voices: &mut [Voice],
    age: &mut u64,
    note: &NoteStart,
    rate: f32,
) {
    let glide = mono_glide(project, note.channel, rate);
    if glide.is_some_and(|glide| glide_held(voices, age, note, glide)) {
        // The glide carries on its own note, but still stops its group's.
        cut_for(project, voices, note, false);
        return;
    }
    cut_for(project, voices, note, true);
    start_voice(voices, age, note);
}

/// Stops (with a quick fade) every sounding note the new one cuts: notes of
/// other channels in its cut group, and (with `own`) its own channel's when
/// it is in a cut group or mono.
fn cut_for(project: &Project, voices: &mut [Voice], note: &NoteStart, own: bool) {
    let cutting = |channel: usize| match project.channels.get(channel).map(|c| &c.instrument) {
        Some(Instrument::Sampler(s)) => Some((s.cut, s.mono)),
        _ => None,
    };
    let Some((group, mono)) = cutting(note.channel) else {
        return;
    };
    if group == 0 && !mono {
        return;
    }
    for voice in voices
        .iter_mut()
        .filter(|v| v.active && v.starts_by(note.delay))
    {
        let mine = voice.channel == note.channel;
        if mine && !own {
            continue;
        }
        let same_group = group != 0 && cutting(voice.channel).is_some_and(|(g, _)| g == group);
        if same_group || (mono && mine) {
            voice.cut_after(note.delay);
        }
    }
}

/// On a mono channel: glides the newest note still held when this one
/// starts to its pitch. False when there is none.
fn glide_held(voices: &mut [Voice], age: &mut u64, note: &NoteStart, glide: u32) -> bool {
    let held = voices
        .iter_mut()
        .filter(|v| v.channel == note.channel && v.held_after(note.delay))
        .max_by_key(|v| v.age);
    let Some(voice) = held else {
        return false;
    };
    *age += 1;
    voice.legato(note, glide, *age);
    true
}

/// Starts a note on a free voice, stealing the oldest when all are busy.
fn start_voice(voices: &mut [Voice], age: &mut u64, note: &NoteStart) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use fader_core::{Channel, TICKS_PER_STEP};

    /// Two overlapping notes: C2 for 8 steps, and G2 from step 4.
    fn overlapping(channel: Channel) -> Vec<Voice> {
        let mut project = Project::new();
        project.add_channel(channel);
        let note = |step: u32, len: u32, pitch: u8| Note {
            start: step * TICKS_PER_STEP,
            len: len * TICKS_PER_STEP,
            pitch,
            vel: 100,
            pan: 0.0,
            slide: false,
        };
        *project.patterns[0].notes_mut(0) = vec![note(0, 8, 36), note(4, 4, 43)];
        let mut voices = vec![Voice::idle(); 8];
        let span = Span {
            from: 0.0,
            to: project.pattern_ticks(0) as f64,
            offset: 0.0,
            ticks_per_frame: 0.01,
            rate: 48_000.0,
        };
        trigger(&project, &mut voices, &mut 0, 0, None, span, None);
        voices
    }

    #[test]
    fn the_bass_glides_overlapping_notes_on_one_voice() {
        let voices = overlapping(Channel::bass("Bass"));
        let playing: Vec<&Voice> = voices.iter().filter(|v| v.active).collect();
        assert_eq!(playing.len(), 1);
        assert_eq!(playing[0].slide_target(), 7.0);
    }

    #[test]
    fn a_poly_synth_plays_both_notes() {
        let voices = overlapping(Channel::synth("Keys"));
        assert_eq!(voices.iter().filter(|v| v.active).count(), 2);
    }
}
