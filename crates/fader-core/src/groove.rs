//! Groove tools: swing, step rolls (hat rolls) and chopping notes into
//! repeats. Pure functions over notes; the project and the engine call them.

use crate::{Note, ROOT_NOTE, TICKS_PER_STEP};

/// The roll sizes the channel rack offers: notes per step.
pub const ROLLS: [u32; 6] = [1, 2, 3, 4, 6, 8];
/// The quietest note of a velocity ramp, as a part of the loudest.
const RAMP_FLOOR: f32 = 0.35;
const PAIR: f64 = (TICKS_PER_STEP * 2) as f64;

/// Where a note starting at `tick` is heard once swung. Inside every pair
/// of 16ths the second is pushed late by up to half a step, and anything
/// between moves in proportion, so rolls swing smoothly too. Nothing ever
/// leaves its own pair, so a pattern's notes stay inside the pattern.
pub fn swung(tick: u32, swing: f32) -> f64 {
    let tick = f64::from(tick);
    let swing = f64::from(swing.clamp(0.0, 1.0));
    if swing == 0.0 {
        return tick;
    }
    let pair = (tick / PAIR).floor() * PAIR;
    let into = tick - pair;
    let half = PAIR / 2.0;
    let mid = half + swing * half / 2.0;
    let moved = if into < half {
        into * mid / half
    } else {
        mid + (into - half) * (PAIR - mid) / half
    };
    pair + moved
}

/// How the notes of a roll or chop get louder or quieter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ramp {
    Flat,
    /// Quiet to loud: a build into the next hit.
    Up,
    /// Loud to quiet.
    Down,
}

impl Ramp {
    pub const ALL: [Ramp; 3] = [Ramp::Flat, Ramp::Up, Ramp::Down];

    pub fn label(self) -> &'static str {
        match self {
            Ramp::Flat => "Even",
            Ramp::Up => "Rising",
            Ramp::Down => "Falling",
        }
    }

    /// The velocity of note `index` of `count`, the loudest being `vel`.
    fn vel(self, vel: u8, index: usize, count: usize) -> u8 {
        // A lone hit has nothing to ramp across: it keeps its velocity.
        if count <= 1 {
            return vel;
        }
        let t = index as f32 / (count - 1) as f32;
        let part = match self {
            Ramp::Flat => 1.0,
            Ramp::Up => RAMP_FLOOR + (1.0 - RAMP_FLOOR) * t,
            Ramp::Down => 1.0 - (1.0 - RAMP_FLOOR) * t,
        };
        ((f32::from(vel) * part).round() as u8).clamp(1, 127)
    }
}

/// The notes of `notes` with step `step` turned into a roll of `count` even
/// hits (1 puts a rolled step back to a single hit, and leaves a step that
/// is not rolled as it is). The first note already in the step gives the
/// pitch, velocity and pan; an empty step rolls the root note.
pub fn rolled(notes: &[Note], step: u32, count: u32, ramp: Ramp) -> Vec<Note> {
    let count = count.clamp(1, TICKS_PER_STEP);
    let start = step * TICKS_PER_STEP;
    let range = start..start + TICKS_PER_STEP;
    if count == 1 && hits_in_step(notes, step) <= 1 {
        return notes.to_vec();
    }
    let model = notes
        .iter()
        .filter(|n| range.contains(&n.start))
        .min_by_key(|n| n.start)
        .cloned()
        .unwrap_or(Note {
            start,
            len: TICKS_PER_STEP,
            pitch: ROOT_NOTE,
            vel: 100,
            pan: 0.0,
            slide: false,
        });
    let len = (TICKS_PER_STEP / count).max(1);
    let hits = (0..count).map(|i| Note {
        start: start + i * TICKS_PER_STEP / count,
        len,
        vel: ramp.vel(model.vel, i as usize, count as usize),
        slide: false,
        ..model.clone()
    });
    notes
        .iter()
        .filter(|n| !range.contains(&n.start))
        .cloned()
        .chain(hits)
        .collect()
}

/// How many hits start inside a step (2 or more is a roll).
pub fn hits_in_step(notes: &[Note], step: u32) -> usize {
    let start = step * TICKS_PER_STEP;
    let range = start..start + TICKS_PER_STEP;
    notes.iter().filter(|n| range.contains(&n.start)).count()
}

/// Cuts each of `picked` into repeats `unit` ticks long, with a velocity
/// ramp across each note's repeats. Returns every note of the pattern and,
/// separately, the new pieces (to select them).
pub fn chopped(notes: &[Note], picked: &[Note], unit: u32, ramp: Ramp) -> (Vec<Note>, Vec<Note>) {
    let unit = unit.max(1);
    let pieces: Vec<Note> = picked
        .iter()
        .filter(|n| notes.contains(n))
        .flat_map(|n| {
            let count = n.len.div_ceil(unit).max(1) as usize;
            (0..count).map(move |i| {
                let start = n.start + i as u32 * unit;
                Note {
                    start,
                    len: unit.min(n.start + n.len - start),
                    vel: ramp.vel(n.vel, i, count),
                    // Only the first piece of a slide slides; the rest play.
                    slide: n.slide && i == 0,
                    ..n.clone()
                }
            })
        })
        .collect();
    let all = notes
        .iter()
        .filter(|n| !picked.contains(n))
        .cloned()
        .chain(pieces.iter().cloned())
        .collect();
    (all, pieces)
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: u32 = TICKS_PER_STEP;

    fn note(start: u32, len: u32) -> Note {
        Note {
            start,
            len,
            pitch: 64,
            vel: 120,
            pan: 0.25,
            slide: false,
        }
    }

    #[test]
    fn no_swing_leaves_every_tick_where_it_is() {
        for tick in [0, 5, STEP, STEP * 3 + 7] {
            assert_eq!(swung(tick, 0.0), f64::from(tick));
        }
    }

    #[test]
    fn swing_pushes_the_second_sixteenth_late_and_leaves_the_beats() {
        assert_eq!(swung(0, 1.0), 0.0);
        assert_eq!(swung(STEP * 2, 1.0), f64::from(STEP * 2));
        // Full swing: the offbeat 16th lands three quarters through the pair.
        assert_eq!(swung(STEP, 1.0), f64::from(STEP) * 1.5);
        let half = swung(STEP, 0.5);
        assert!(half > f64::from(STEP) && half < f64::from(STEP) * 1.5);
    }

    #[test]
    fn swung_ticks_keep_their_order_and_stay_in_their_pair() {
        let mut last = -1.0;
        for tick in 0..STEP * 4 {
            let at = swung(tick, 0.8);
            assert!(at > last, "tick {tick}");
            assert!(at < f64::from((tick / (STEP * 2) + 1) * STEP * 2));
            last = at;
        }
    }

    #[test]
    fn a_roll_fills_its_step_with_even_hits_like_the_first_note() {
        let notes = vec![note(0, STEP), note(STEP * 2, STEP)];
        let rolled = rolled(&notes, 2, 3, Ramp::Flat);
        let hits: Vec<&Note> = rolled.iter().filter(|n| n.start >= STEP * 2).collect();
        assert_eq!(hits.len(), 3);
        assert_eq!(
            hits.iter().map(|n| n.start).collect::<Vec<_>>(),
            vec![STEP * 2, STEP * 2 + 8, STEP * 2 + 16]
        );
        assert!(hits
            .iter()
            .all(|n| n.len == 8 && n.pitch == 64 && n.pan == 0.25));
        assert!(rolled.contains(&note(0, STEP)), "other steps are kept");
    }

    #[test]
    fn rolling_an_empty_step_rolls_the_root_and_one_puts_back_a_single_hit() {
        let rolled_once = rolled(&[], 1, 4, Ramp::Flat);
        assert_eq!(rolled_once.len(), 4);
        assert!(rolled_once.iter().all(|n| n.pitch == ROOT_NOTE));
        let single = rolled(&rolled_once, 1, 1, Ramp::Flat);
        assert_eq!(single.len(), 1);
        assert_eq!((single[0].start, single[0].len), (STEP, STEP));
        assert_eq!(hits_in_step(&rolled_once, 1), 4);
    }

    #[test]
    fn a_rising_roll_gets_louder_up_to_the_first_notes_velocity() {
        let rolled = rolled(&[note(0, STEP)], 0, 4, Ramp::Up);
        let vels: Vec<u8> = rolled.iter().map(|n| n.vel).collect();
        assert!(vels.windows(2).all(|w| w[0] < w[1]), "{vels:?}");
        assert_eq!(*vels.last().unwrap(), 120);
        let falling = super::rolled(&[note(0, STEP)], 0, 4, Ramp::Down);
        assert_eq!(falling[0].vel, 120);
        assert!(falling[3].vel < falling[0].vel);
    }

    #[test]
    fn chopping_cuts_picked_notes_into_repeats_and_keeps_the_others() {
        let long = note(0, STEP * 4);
        let other = note(STEP * 8, STEP);
        let notes = vec![long.clone(), other.clone()];
        let (all, pieces) = chopped(&notes, &[long], 16, Ramp::Flat);
        assert_eq!(pieces.len(), 6, "96 ticks in 16-tick triplet 32nds");
        assert!(pieces.iter().all(|n| n.len == 16 && n.pitch == 64));
        assert_eq!(pieces[5].start, 80);
        assert_eq!(all.len(), 7);
        assert!(all.contains(&other));
    }

    #[test]
    fn a_chop_that_does_not_divide_evenly_shortens_the_last_piece() {
        let notes = vec![note(0, 30)];
        let (_, pieces) = chopped(&notes, &notes, 12, Ramp::Flat);
        assert_eq!(
            pieces.iter().map(|n| n.len).collect::<Vec<_>>(),
            vec![12, 12, 6]
        );
    }

    #[test]
    fn a_single_hit_keeps_its_full_velocity_whatever_the_ramp() {
        for ramp in Ramp::ALL {
            assert_eq!(rolled(&[note(0, STEP)], 0, 1, ramp)[0].vel, 120, "{ramp:?}");
            let (_, pieces) = chopped(&[note(0, 8)], &[note(0, 8)], 8, ramp);
            assert_eq!(pieces[0].vel, 120, "{ramp:?}");
        }
    }

    #[test]
    fn one_on_a_step_that_is_not_rolled_leaves_it_alone() {
        let long = vec![note(0, STEP * 4)];
        assert_eq!(rolled(&long, 0, 1, Ramp::Flat), long);
    }

    #[test]
    fn chopping_a_slide_note_gives_one_slide_then_plain_notes() {
        let slide = Note {
            slide: true,
            ..note(0, 32)
        };
        let (_, pieces) = chopped(
            std::slice::from_ref(&slide),
            std::slice::from_ref(&slide),
            8,
            Ramp::Flat,
        );
        assert!(pieces[0].slide);
        assert!(pieces[1..].iter().all(|n| !n.slide));
    }
}
