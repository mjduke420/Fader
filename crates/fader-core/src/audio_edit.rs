//! Trimming and chopping a recording where it plays in a pattern: working out
//! which part of the file sounds when, and putting the pieces back in time.

use crate::{
    Channel, Instrument, Note, Project, MAX_CHANNELS, MAX_PATTERN_BARS, PPQ, TICKS_PER_BAR,
};
use std::ops::Range;
use std::path::{Path, PathBuf};

/// A piece of a recording, and the notes' time it plays at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cut {
    pub frames: Range<usize>,
    pub start: u32,
    pub len: u32,
}

/// A cut saved to a file, ready to go into the pattern.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    pub name: String,
    pub path: PathBuf,
    pub start: u32,
    pub len: u32,
}

/// The file a channel plays, if it is a sampler with one.
pub fn audio_path(channel: &Channel) -> Option<&Path> {
    match &channel.instrument {
        Instrument::Sampler(params) => params.path.as_deref(),
        _ => None,
    }
}

impl Project {
    /// The channels that play a recording or sample in a pattern.
    pub fn audio_channels(&self, pattern: usize) -> Vec<usize> {
        let Some(pattern) = self.patterns.get(pattern) else {
            return Vec::new();
        };
        (0..self.channels.len())
            .filter(|&c| !pattern.notes(c).is_empty() && audio_path(&self.channels[c]).is_some())
            .collect()
    }

    /// The one note that plays a channel's recording forwards in a pattern.
    /// `None` when there is no single place its pieces belong: it plays
    /// several times (a drum), backwards, or not at all.
    fn single_note(&self, pattern: usize, channel: usize) -> Option<&Note> {
        match &self.channels.get(channel)?.instrument {
            Instrument::Sampler(params) if !params.reverse => {}
            _ => return None,
        }
        match self.patterns.get(pattern)?.notes(channel) {
            [note] => Some(note),
            _ => None,
        }
    }

    /// Whether pieces of a channel's recording can be put back in time.
    pub fn can_place_audio(&self, pattern: usize, channel: usize) -> bool {
        self.single_note(pattern, channel).is_some()
    }

    /// Lines parts of a recording (`total` frames at `rate`) up with the
    /// pattern it plays in, so each sounds exactly when it did. Cuts move to
    /// the tick they fall in, about 5 ms at most, and parts that were never
    /// heard are left out. `None` if it has no single place.
    pub fn place_audio(
        &self,
        pattern: usize,
        channel: usize,
        parts: &[Range<usize>],
        rate: u32,
        total: usize,
    ) -> Option<Vec<Cut>> {
        let note = self.single_note(pattern, channel)?;
        let Instrument::Sampler(params) = &self.channels[channel].instrument else {
            return None;
        };
        // One that follows the tempo keeps its length whatever it is tuned to.
        let (tune, bpm) = if params.follow_bpm > 0.0 {
            (0.0, params.follow_bpm)
        } else {
            (params.tune, self.bpm)
        };
        let semitones = f64::from(note.pitch) - f64::from(params.root) + f64::from(tune);
        let speed = f64::from(rate) * 2f64.powf(semitones / 12.0);
        let per_tick = speed * 60.0 / (f64::from(bpm) * f64::from(PPQ));
        let first = f64::from(params.start) * total.saturating_sub(1) as f64;
        let room = self.pattern_ticks(pattern).saturating_sub(note.start);
        let most = if params.one_shot {
            room
        } else {
            note.len.min(room)
        };
        let ticks = |frame: usize| (frame as f64 - first) / per_tick;
        let frame = |tick: u32| ((first + f64::from(tick) * per_tick).round() as usize).min(total);
        let cuts = parts.iter().filter_map(|part| {
            // A hair over, so a cut already on a tick does not slip back one.
            let from = (ticks(part.start) + 1e-3).floor().max(0.0) as u32;
            // A part that runs into the next ends where that one begins.
            let joined = parts.iter().any(|other| other.start == part.end);
            let end = ticks(part.end.min(total));
            let to = if joined {
                (end + 1e-3).floor()
            } else {
                (end - 1e-3).ceil()
            };
            let to = (to.max(0.0) as u32).min(most);
            let frames = frame(from)..frame(to);
            (from < to && !frames.is_empty()).then(|| Cut {
                frames,
                start: note.start + from,
                len: to - from,
            })
        });
        Some(cuts.collect())
    }

    /// A channel only this pattern plays, so changing it changes nothing
    /// else: the channel itself, or a copy with this pattern's notes.
    fn own_channel(&mut self, pattern: usize, channel: usize) -> Option<usize> {
        self.channels.get(channel)?;
        let shared = self
            .patterns
            .iter()
            .enumerate()
            .any(|(p, other)| p != pattern && !other.notes(channel).is_empty());
        if !shared {
            return Some(channel);
        }
        if self.channels.len() >= MAX_CHANNELS {
            return None;
        }
        let copy = self.add_channel(self.channels[channel].clone());
        let notes = self.patterns.get_mut(pattern)?;
        let moved = std::mem::take(notes.notes_mut(channel));
        *notes.notes_mut(copy) = moved;
        Some(copy)
    }

    /// Makes a pattern play another file where it played a channel's, with
    /// the same notes. Other patterns keep the old one. Returns the channel;
    /// `None`, changing nothing, if the project is full.
    pub fn swap_audio(&mut self, pattern: usize, channel: usize, path: PathBuf) -> Option<usize> {
        audio_path(self.channels.get(channel)?)?;
        let channel = self.own_channel(pattern, channel)?;
        if let Instrument::Sampler(params) = &mut self.channels[channel].instrument {
            params.path = Some(path);
            params.start = 0.0;
        }
        Some(channel)
    }

    /// Puts pieces of a channel's recording in its place, each on a channel
    /// like it. With `from_top` they move so the first starts the pattern,
    /// which becomes as short as they need. `None`, changing nothing, if
    /// there is nothing to put back or no room for it.
    pub fn replace_audio(
        &mut self,
        pattern: usize,
        channel: usize,
        pieces: &[Piece],
        from_top: bool,
    ) -> Option<()> {
        let note = self.single_note(pattern, channel)?.clone();
        let first = pieces.iter().map(|p| p.start).min()?;
        // One more than needed when the channel is the pattern's own.
        if self.channels.len() + pieces.len() > MAX_CHANNELS {
            return None;
        }
        let own = self.own_channel(pattern, channel)?;
        let template = self.channels[own].clone();
        let shift = if from_top { first } else { 0 };
        for (index, piece) in pieces.iter().enumerate() {
            let target = if index == 0 {
                own
            } else {
                self.add_channel(template.clone())
            };
            let channel = &mut self.channels[target];
            channel.name = piece.name.clone();
            if let Instrument::Sampler(params) = &mut channel.instrument {
                params.path = Some(piece.path.clone());
                params.start = 0.0;
            }
            *self.patterns[pattern].notes_mut(target) = vec![Note {
                start: piece.start - shift,
                len: piece.len,
                ..note.clone()
            }];
        }
        if from_top {
            let pattern = &mut self.patterns[pattern];
            let ends = pattern.notes.iter().flatten().map(|n| n.start + n.len);
            let end = ends.max().unwrap_or(0);
            let bars = end.div_ceil(TICKS_PER_BAR).clamp(1, MAX_PATTERN_BARS);
            pattern.bars = pattern.bars.min(bars);
        }
        Some(())
    }
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)] // One part to keep is a list of one.
mod tests {
    use super::*;
    use crate::singing::VocalPlace;

    const RATE: u32 = 48_000;

    /// A two-bar vocal at 120 bpm: four seconds, 250 frames a tick.
    fn sung() -> (Project, usize, usize) {
        let mut p = Project::new();
        p.bpm = 120.0;
        let place = VocalPlace::Pattern;
        let added = p.add_vocal("Vocal 001", "/v.wav".into(), 2, place).unwrap();
        (p, added.pattern, added.channel)
    }

    fn piece(name: &str, cut: &Cut) -> Piece {
        Piece {
            name: name.into(),
            path: format!("/{name}.wav").into(),
            start: cut.start,
            len: cut.len,
        }
    }

    #[test]
    fn only_channels_with_a_file_and_notes_can_be_edited() {
        let (mut p, pattern, channel) = sung();
        p.add_channel(Channel::sampler("Unused", Some("/u.wav".into())));
        let synth = p.add_channel(Channel::synth("Synth"));
        p.toggle_step(pattern, synth, 0);
        assert_eq!(p.audio_channels(pattern), vec![channel]);
        assert!(p.audio_channels(0).is_empty());
        assert!(p.audio_channels(99).is_empty());
    }

    #[test]
    fn a_part_plays_when_it_was_sung() {
        let (p, pattern, channel) = sung();
        // From one second to two and a half, which are beats 3 to 6.
        let parts = [48_000..120_000];
        let cuts = p
            .place_audio(pattern, channel, &parts, RATE, 192_000)
            .unwrap();
        let expected = Cut {
            frames: 48_000..120_000,
            start: 2 * PPQ,
            len: 3 * PPQ,
        };
        assert_eq!(cuts, vec![expected]);
    }

    #[test]
    fn slices_off_the_grid_still_join_up_and_keep_their_place() {
        let (p, pattern, channel) = sung();
        let parts = [100..30_111, 30_111..77_777, 77_777..150_001];
        let cuts = p
            .place_audio(pattern, channel, &parts, RATE, 192_000)
            .unwrap();
        assert_eq!(cuts.len(), 3);
        for pair in cuts.windows(2) {
            assert_eq!(pair[0].frames.end, pair[1].frames.start);
            assert_eq!(pair[0].start + pair[0].len, pair[1].start);
        }
        for (cut, part) in cuts.iter().zip(&parts) {
            assert_eq!(cut.frames.start, cut.start as usize * 250, "in time");
            assert!(cut.frames.start <= part.start && part.start - cut.frames.start < 250);
        }
        assert!(cuts[2].frames.end >= 150_001, "nothing selected is lost");
    }

    #[test]
    fn what_was_never_heard_is_left_out() {
        let (mut p, pattern, channel) = sung();
        // The file runs on a second after its note ends.
        let parts = [180_000..240_000, 200_000..240_000];
        let cuts = p
            .place_audio(pattern, channel, &parts, RATE, 240_000)
            .unwrap();
        assert_eq!(cuts.len(), 1);
        assert_eq!(cuts[0].frames, 180_000..192_000);
        // An octave up, the same file goes by in half the time.
        if let Instrument::Sampler(params) = &mut p.channels[channel].instrument {
            params.tune = 12.0;
            params.follow_bpm = 0.0;
        }
        let cuts = p.place_audio(pattern, channel, &[96_000..144_000], RATE, 192_000);
        assert_eq!(cuts.unwrap()[0].start, 2 * PPQ);
    }

    #[test]
    fn a_vocal_that_follows_the_tempo_is_cut_in_the_same_place_at_any() {
        let (mut p, pattern, channel) = sung();
        let parts = [48_000..120_000];
        let before = p.place_audio(pattern, channel, &parts, RATE, 192_000);
        p.bpm = 90.0;
        assert_eq!(
            p.place_audio(pattern, channel, &parts, RATE, 192_000),
            before
        );
    }

    #[test]
    fn chopping_gives_each_slice_a_channel_like_the_first() {
        let (mut p, pattern, channel) = sung();
        p.channels[channel].volume = 0.6;
        p.channels[channel].mixer_track = 3;
        let parts = [0..48_000, 48_000..96_000, 96_000..192_000];
        let cuts = p
            .place_audio(pattern, channel, &parts, RATE, 192_000)
            .unwrap();
        let pieces: Vec<Piece> = ["a", "b", "c"]
            .iter()
            .zip(&cuts)
            .map(|(n, c)| piece(n, c))
            .collect();
        let before = p.channels.len();
        p.replace_audio(pattern, channel, &pieces, false).unwrap();
        assert_eq!(p.channels.len(), before + 2);
        let channels = p.audio_channels(pattern);
        assert_eq!(channels.len(), 3);
        for (index, &c) in channels.iter().enumerate() {
            let slice = &p.channels[c];
            assert_eq!((slice.volume, slice.mixer_track), (0.6, 3));
            assert_eq!(audio_path(slice), Some(pieces[index].path.as_path()));
            let notes = p.patterns[pattern].notes(c);
            assert_eq!((notes[0].start, notes[0].vel), (pieces[index].start, 127));
        }
        assert_eq!(p.patterns[pattern].bars, 2, "as long as it was");
        let mut checked = p.clone();
        checked.sanitize();
        assert_eq!(checked, p, "nothing sanitize has to change");
    }

    #[test]
    fn a_trim_can_start_the_pattern_and_shortens_it() {
        let (mut p, pattern, channel) = sung();
        let cuts = p.place_audio(pattern, channel, &[96_000..150_000], RATE, 192_000);
        let pieces = [piece("a", &cuts.unwrap()[0])];
        p.replace_audio(pattern, channel, &pieces, true).unwrap();
        assert_eq!(p.patterns[pattern].notes(channel)[0].start, 0);
        assert_eq!(p.patterns[pattern].bars, 1);
    }

    #[test]
    fn a_channel_another_pattern_plays_is_left_as_it_is() {
        let (mut p, pattern, channel) = sung();
        p.toggle_step(0, channel, 0);
        let original = p.channels[channel].clone();
        let cuts = p.place_audio(pattern, channel, &[0..48_000], RATE, 192_000);
        let pieces = [piece("a", &cuts.unwrap()[0])];
        p.replace_audio(pattern, channel, &pieces, false).unwrap();
        assert_eq!(p.channels[channel], original);
        assert_eq!(p.patterns[0].notes(channel).len(), 1);
        assert!(p.patterns[pattern].notes(channel).is_empty());
        assert_eq!(p.audio_channels(pattern).len(), 1);
    }

    #[test]
    fn a_drum_has_no_single_place_but_can_be_swapped() {
        let mut p = Project::new();
        let kick = p.add_channel(Channel::sampler("Kick", Some("/k.wav".into())));
        p.toggle_step(0, kick, 0);
        p.toggle_step(0, kick, 4);
        assert!(!p.can_place_audio(0, kick));
        assert_eq!(p.place_audio(0, kick, &[0..10], RATE, 100), None);
        assert_eq!(p.swap_audio(0, kick, "/short.wav".into()), Some(kick));
        assert_eq!(p.patterns[0].notes(kick).len(), 2);
        assert_eq!(audio_path(&p.channels[kick]), Some(Path::new("/short.wav")));
    }

    #[test]
    fn a_full_project_is_left_alone() {
        let (mut p, pattern, channel) = sung();
        while p.channels.len() < MAX_CHANNELS {
            p.add_channel(Channel::synth("S"));
        }
        let before = p.clone();
        let parts = [0..48_000, 48_000..96_000];
        let cuts = p
            .place_audio(pattern, channel, &parts, RATE, 192_000)
            .unwrap();
        let pieces: Vec<Piece> = cuts.iter().map(|c| piece("a", c)).collect();
        assert_eq!(p.replace_audio(pattern, channel, &pieces, false), None);
        assert_eq!(p, before);
    }
}
