//! The song's key, and chords built in it.

use crate::singing::Scale;
use crate::{Instrument, Note, Project};
use serde::{Deserialize, Serialize};

/// The key and scale a song is written in. Chromatic is no key: any note.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SongKey {
    /// 0 (C) to 11 (B).
    pub root: u8,
    pub scale: Scale,
}

impl SongKey {
    pub fn allows(self, pitch: u8) -> bool {
        self.scale.has(i32::from(pitch) - i32::from(self.root))
    }

    /// The nearest note in the key; the lower of two as near.
    pub fn nearest(self, pitch: u8) -> u8 {
        (0..12u8)
            .flat_map(|away| [pitch.checked_sub(away), pitch.checked_add(away)])
            .flatten()
            .find(|&p| p <= 127 && self.allows(p))
            .unwrap_or(pitch)
    }

    /// Moves notes into the key.
    pub fn snap(self, notes: &mut [Note]) {
        for note in notes {
            note.pitch = self.nearest(note.pitch);
        }
    }

    /// How many notes of the key are below a pitch.
    fn degree(self, pitch: u8) -> i32 {
        (0..pitch).filter(|&p| self.allows(p)).count() as i32
    }

    /// Notes of the key from one pitch up to another.
    pub fn steps_between(self, from: u8, to: u8) -> i32 {
        self.degree(self.nearest(to)) - self.degree(self.nearest(from))
    }

    /// Moves notes up or down by notes of the key, so a chord moved stays in
    /// it. The move stops where the first of them would leave the keyboard.
    pub fn shift(self, notes: &mut [Note], steps: i32) {
        let degrees = || notes.iter().map(|n| self.degree(self.nearest(n.pitch)));
        let (Some(low), Some(high)) = (degrees().min(), degrees().max()) else {
            return;
        };
        let ladder: Vec<u8> = (0..=127).filter(|&p| self.allows(p)).collect();
        let steps = steps.clamp(-low, ladder.len() as i32 - 1 - high);
        if steps == 0 {
            return;
        }
        for note in notes {
            let degree = self.degree(self.nearest(note.pitch)) + steps;
            note.pitch = ladder[degree as usize];
        }
    }

    pub(crate) fn sanitize(&mut self) {
        self.root %= 12;
    }
}

impl Project {
    /// The key a channel's notes are in: none for a drum or a sliced break,
    /// whose keys pick a sound and not a pitch. A one-shot set to mono is
    /// played as a bass (an 808), so it has one.
    pub fn channel_key(&self, channel: usize) -> SongKey {
        match self.channels.get(channel).map(|c| &c.instrument) {
            Some(Instrument::Sampler(s)) if !s.slices.is_empty() || (s.one_shot && !s.mono) => {
                SongKey::default()
            }
            _ => self.key,
        }
    }

    /// The key a channel's new notes must keep to: none with the lock off.
    pub fn locked_key(&self, channel: usize) -> SongKey {
        if self.key_lock {
            self.channel_key(channel)
        } else {
            SongKey::default()
        }
    }

    /// The note the vocoder sings for a key held down.
    pub fn vocoder_note(&self, pitch: u8) -> u8 {
        if self.key_lock {
            self.key.nearest(pitch)
        } else {
            pitch
        }
    }
}

/// What the chord tool puts on top of the note clicked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChordKind {
    /// Every other note of the key: always fits the song.
    InKey,
    InKeySeventh,
    Major,
    Minor,
    MajorSeventh,
    MinorSeventh,
    DominantSeventh,
    Sus2,
    Sus4,
    Diminished,
    Power,
}

impl ChordKind {
    pub const ALL: [ChordKind; 11] = [
        ChordKind::InKey,
        ChordKind::InKeySeventh,
        ChordKind::Major,
        ChordKind::Minor,
        ChordKind::MajorSeventh,
        ChordKind::MinorSeventh,
        ChordKind::DominantSeventh,
        ChordKind::Sus2,
        ChordKind::Sus4,
        ChordKind::Diminished,
        ChordKind::Power,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ChordKind::InKey => "In key",
            ChordKind::InKeySeventh => "In key, 7th",
            ChordKind::Major => "Major",
            ChordKind::Minor => "Minor",
            ChordKind::MajorSeventh => "Major 7th",
            ChordKind::MinorSeventh => "Minor 7th",
            ChordKind::DominantSeventh => "Dominant 7th",
            ChordKind::Sus2 => "Sus 2",
            ChordKind::Sus4 => "Sus 4",
            ChordKind::Diminished => "Diminished",
            ChordKind::Power => "Power",
        }
    }

    /// The chord's notes from `root` up, leaving out any too high to play.
    pub fn pitches(self, root: u8, key: SongKey) -> Vec<u8> {
        let fixed: &[u8] = match self {
            ChordKind::InKey => return stacked(root, key, 3),
            ChordKind::InKeySeventh => return stacked(root, key, 4),
            ChordKind::Major => &[0, 4, 7],
            ChordKind::Minor => &[0, 3, 7],
            ChordKind::MajorSeventh => &[0, 4, 7, 11],
            ChordKind::MinorSeventh => &[0, 3, 7, 10],
            ChordKind::DominantSeventh => &[0, 4, 7, 10],
            ChordKind::Sus2 => &[0, 2, 7],
            ChordKind::Sus4 => &[0, 5, 7],
            ChordKind::Diminished => &[0, 3, 6],
            ChordKind::Power => &[0, 7, 12],
        };
        let up = fixed.iter().filter_map(|&up| root.checked_add(up));
        up.filter(|&p| p <= 127).collect()
    }
}

/// `count` notes from `root`, each two steps of the key's seven-note scale
/// above the last.
fn stacked(root: u8, key: SongKey, count: usize) -> Vec<u8> {
    // Scales with gaps borrow the notes of the full scale they come from;
    // no key at all is major on whatever note was clicked.
    let key = match key.scale {
        Scale::Chromatic => SongKey {
            root: root % 12,
            scale: Scale::Major,
        },
        Scale::MajorPentatonic => SongKey {
            scale: Scale::Major,
            ..key
        },
        Scale::MinorPentatonic | Scale::Blues => SongKey {
            scale: Scale::Minor,
            ..key
        },
        Scale::Major | Scale::Minor | Scale::HarmonicMinor => key,
    };
    let above = (root + 1..=127).filter(|&p| key.allows(p));
    let thirds = above.skip(1).step_by(2).take(count - 1);
    std::iter::once(root).chain(thirds).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const A_MINOR: SongKey = SongKey {
        root: 9,
        scale: Scale::Minor,
    };

    #[test]
    fn notes_snap_to_the_nearest_in_the_key() {
        assert_eq!(A_MINOR.nearest(60), 60);
        assert_eq!(A_MINOR.nearest(61), 60, "C sharp to C");
        assert_eq!(A_MINOR.nearest(0), 0);
        assert!((0..=127).all(|p| A_MINOR.allows(A_MINOR.nearest(p))));
        assert!((0..=127).all(|p| SongKey::default().nearest(p) == p));
    }

    #[test]
    fn a_chord_moved_along_the_key_stays_in_it() {
        let chord = |pitches: [u8; 3]| {
            pitches.map(|pitch| Note {
                start: 0,
                len: 1,
                pitch,
                vel: 100,
                pan: 0.0,
                slide: false,
            })
        };
        let mut notes = chord([57, 60, 64]);
        assert_eq!(A_MINOR.steps_between(57, 59), 1);
        A_MINOR.shift(&mut notes, 1);
        assert_eq!(notes, chord([59, 62, 65]), "A minor to B diminished");
        A_MINOR.shift(&mut notes, 1_000);
        assert_eq!(notes[2].pitch, 127, "as far as it goes");
        assert!(notes.iter().all(|n| A_MINOR.allows(n.pitch)));
        let mut free = chord([57, 60, 64]);
        SongKey::default().shift(&mut free, 1);
        assert_eq!(free, chord([58, 61, 65]), "semitones with no key");
    }

    #[test]
    fn the_lock_leaves_drums_and_slices_alone() {
        use crate::Channel;
        let mut p = Project::new();
        p.key = A_MINOR;
        let synth = p.add_channel(Channel::synth("Lead"));
        let drum = p.add_channel(Channel::sampler("Kick", None));
        let mut bass = Channel::sampler("808", None);
        let mut sliced = bass.clone();
        if let (Instrument::Sampler(b), Instrument::Sampler(s)) =
            (&mut bass.instrument, &mut sliced.instrument)
        {
            b.mono = true;
            (s.mono, s.slices) = (true, vec![0.0, 0.5]);
        }
        let (bass, sliced) = (p.add_channel(bass), p.add_channel(sliced));
        let played = |p: &Project| {
            [synth, drum, bass, sliced].map(|channel| p.locked_key(channel).nearest(61))
        };
        assert_eq!(played(&p), [60, 61, 60, 61]);
        assert_eq!(p.vocoder_note(61), 60);
        p.key_lock = false;
        assert_eq!(played(&p), [61; 4]);
        assert_eq!(p.vocoder_note(61), 61);
    }

    #[test]
    fn chords_in_key_are_the_ones_the_key_has() {
        let chord = |root| ChordKind::InKey.pitches(root, A_MINOR);
        assert_eq!(chord(57), [57, 60, 64], "A minor");
        assert_eq!(chord(53), [53, 57, 60], "F major");
        assert_eq!(chord(59), [59, 62, 65], "B diminished");
        assert_eq!(
            ChordKind::InKeySeventh.pitches(55, A_MINOR),
            [55, 59, 62, 65],
            "G7"
        );
        let none = SongKey::default();
        assert_eq!(ChordKind::InKey.pitches(62, none), [62, 66, 69]);
        let blues = SongKey {
            scale: Scale::Blues,
            ..A_MINOR
        };
        assert_eq!(ChordKind::InKey.pitches(57, blues), [57, 60, 64]);
    }

    #[test]
    fn chords_never_leave_the_keyboard() {
        for kind in ChordKind::ALL {
            for root in 0..=127 {
                let pitches = kind.pitches(root, A_MINOR);
                assert_eq!(pitches[0], root);
                assert!(pitches.iter().all(|&p| p <= 127), "{kind:?} on {root}");
            }
        }
    }
}
