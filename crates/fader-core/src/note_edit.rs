//! Editing groups of notes in the piano roll: picking them with a box,
//! moving, deleting, copying and pasting. Selections are kept as the notes
//! themselves (not indices), so they stay right after undo or outside edits.
//! Every function returns new notes and leaves its inputs alone.

use crate::Note;
use std::ops::{Range, RangeInclusive};

/// The notes that overlap a box of `ticks` by `pitches`.
pub fn in_box(notes: &[Note], ticks: Range<u32>, pitches: RangeInclusive<u8>) -> Vec<Note> {
    notes
        .iter()
        .filter(|n| {
            let end = n.start.saturating_add(n.len);
            pitches.contains(&n.pitch) && n.start < ticks.end && end > ticks.start
        })
        .cloned()
        .collect()
}

/// `notes` without the selected ones.
pub fn without(notes: &[Note], selected: &[Note]) -> Vec<Note> {
    notes
        .iter()
        .filter(|n| !selected.contains(n))
        .cloned()
        .collect()
}

/// The selected notes as a clipboard: in time order, the first starting at 0.
pub fn to_clipboard(selected: &[Note]) -> Vec<Note> {
    let first = selected.iter().map(|n| n.start).min().unwrap_or(0);
    let mut clip: Vec<Note> = selected
        .iter()
        .map(|n| Note {
            start: n.start - first,
            ..n.clone()
        })
        .collect();
    clip.sort_by_key(|n| (n.start, n.pitch));
    clip
}

/// Where the clipboard's notes end, from its start.
pub fn clipboard_length(clip: &[Note]) -> u32 {
    clip.iter()
        .map(|n| n.start.saturating_add(n.len))
        .max()
        .unwrap_or(0)
}

/// `notes` with the clipboard pasted starting at `at`, and the pasted notes
/// (to become the selection). Notes that would start at or after
/// `last_tick` are left out.
pub fn pasted(notes: &[Note], clip: &[Note], at: u32, last_tick: u32) -> (Vec<Note>, Vec<Note>) {
    let added: Vec<Note> = clip
        .iter()
        .map(|n| Note {
            start: n.start.saturating_add(at),
            ..n.clone()
        })
        .filter(|n| n.start < last_tick)
        .collect();
    let mut all = notes.to_vec();
    all.extend(added.iter().cloned());
    (all, added)
}

/// `notes` with the selected ones moved by `ticks` and `semitones`, and the
/// moved notes. The move is limited so the whole group stays inside
/// 0..`last_tick` and the playable pitches, keeping its shape.
pub fn moved(
    notes: &[Note],
    selected: &[Note],
    ticks: i64,
    semitones: i32,
    last_tick: u32,
) -> (Vec<Note>, Vec<Note>) {
    let picked: Vec<&Note> = notes.iter().filter(|n| selected.contains(n)).collect();
    if picked.is_empty() {
        return (notes.to_vec(), Vec::new());
    }
    let earliest = picked.iter().map(|n| i64::from(n.start)).min().unwrap_or(0);
    let latest = picked.iter().map(|n| i64::from(n.start)).max().unwrap_or(0);
    let lowest = picked.iter().map(|n| i32::from(n.pitch)).min().unwrap_or(0);
    let highest = picked.iter().map(|n| i32::from(n.pitch)).max().unwrap_or(0);
    let ticks = ticks.clamp(
        -earliest,
        (i64::from(last_tick) - 1 - latest).max(-earliest),
    );
    let semitones = semitones.clamp(-lowest, 127 - highest);
    let shift = |n: &Note| Note {
        start: (i64::from(n.start) + ticks) as u32,
        pitch: (i32::from(n.pitch) + semitones) as u8,
        ..n.clone()
    };
    let mut moved_notes = Vec::with_capacity(picked.len());
    let all = notes
        .iter()
        .map(|n| {
            if selected.contains(n) {
                let m = shift(n);
                moved_notes.push(m.clone());
                m
            } else {
                n.clone()
            }
        })
        .collect();
    (all, moved_notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(start: u32, len: u32, pitch: u8) -> Note {
        Note {
            start,
            len,
            pitch,
            vel: 100,
            pan: 0.0,
            slide: false,
        }
    }

    fn sample() -> Vec<Note> {
        vec![
            note(0, 24, 60),
            note(48, 24, 64),
            note(96, 48, 67),
            note(200, 24, 40),
        ]
    }

    #[test]
    fn a_box_picks_notes_it_overlaps() {
        let picked = in_box(&sample(), 30..100, 60..=70);
        assert_eq!(picked, vec![note(48, 24, 64), note(96, 48, 67)]);
        assert!(
            in_box(&sample(), 24..48, 0..=127).is_empty(),
            "edges only touch"
        );
    }

    #[test]
    fn deleting_keeps_the_rest_in_order() {
        let left = without(&sample(), &[note(48, 24, 64)]);
        assert_eq!(
            left,
            vec![note(0, 24, 60), note(96, 48, 67), note(200, 24, 40)]
        );
    }

    #[test]
    fn copy_then_paste_puts_the_shape_at_the_new_place() {
        let clip = to_clipboard(&[note(96, 48, 67), note(48, 24, 64)]);
        assert_eq!(clip, vec![note(0, 24, 64), note(48, 48, 67)]);
        assert_eq!(clipboard_length(&clip), 96);
        let (all, added) = pasted(&sample(), &clip, 384, 768);
        assert_eq!(added, vec![note(384, 24, 64), note(432, 48, 67)]);
        assert_eq!(all.len(), 6);
    }

    #[test]
    fn pasting_past_the_end_drops_what_does_not_fit() {
        let clip = to_clipboard(&[note(0, 24, 60), note(48, 24, 62)]);
        let (all, added) = pasted(&[], &clip, 360, 384);
        assert_eq!(added, vec![note(360, 24, 60)]);
        assert_eq!(all.len(), 1);
    }

    #[test]
    fn moving_shifts_only_the_selection() {
        let selected = [note(0, 24, 60), note(48, 24, 64)];
        let (all, moved_notes) = moved(&sample(), &selected, 24, 2, 384);
        assert_eq!(moved_notes, vec![note(24, 24, 62), note(72, 24, 66)]);
        assert_eq!(all[2], note(96, 48, 67));
    }

    #[test]
    fn moving_stops_at_the_edges_without_squashing_the_group() {
        let selected = [note(0, 24, 60), note(48, 24, 64)];
        let (_, left) = moved(&sample(), &selected, -100, 0, 384);
        assert_eq!(left, selected.to_vec(), "already at the start");
        let (_, up) = moved(&sample(), &selected, 0, 100, 384);
        assert_eq!((up[0].pitch, up[1].pitch), (123, 127));
        let (_, right) = moved(&sample(), &selected, 10_000, 0, 384);
        assert_eq!((right[0].start, right[1].start), (335, 383));
    }
}
