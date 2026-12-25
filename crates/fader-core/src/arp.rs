//! The arpeggiator: plays held notes one after another, in time. Notes in a
//! pattern are spread out before the engine gets them, so the pattern itself
//! keeps the chords as written.

use crate::{Note, TICKS_PER_BAR, TICKS_PER_STEP};
use serde::{Deserialize, Serialize};

pub const ARP_MAX_OCTAVES: u8 = 4;
pub const ARP_MIN_GATE: f32 = 0.1;
/// How far apart the notes can be, in ticks, fastest last.
pub const ARP_RATES: [(u32, &str); 7] = [
    (TICKS_PER_BAR / 4, "1/4"),
    (TICKS_PER_STEP * 2, "1/8"),
    (TICKS_PER_STEP * 4 / 3, "1/8T"),
    (TICKS_PER_STEP, "1/16"),
    (TICKS_PER_STEP * 2 / 3, "1/16T"),
    (TICKS_PER_STEP / 2, "1/32"),
    (TICKS_PER_STEP / 3, "1/32T"),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ArpMode {
    #[default]
    Up,
    Down,
    UpDown,
    Random,
}

impl ArpMode {
    pub const ALL: [ArpMode; 4] = [ArpMode::Up, ArpMode::Down, ArpMode::UpDown, ArpMode::Random];

    pub fn label(self) -> &'static str {
        match self {
            ArpMode::Up => "Up",
            ArpMode::Down => "Down",
            ArpMode::UpDown => "Up and down",
            ArpMode::Random => "Random",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Arp {
    pub on: bool,
    pub mode: ArpMode,
    /// Ticks from one note to the next: one of [`ARP_RATES`].
    pub rate: u32,
    /// Octaves it climbs through, 1 to 4.
    pub octaves: u8,
    /// How much of its time each note sounds, up to 1.
    pub gate: f32,
}

impl Default for Arp {
    fn default() -> Self {
        Self {
            on: false,
            mode: ArpMode::Up,
            rate: TICKS_PER_STEP,
            octaves: 1,
            gate: 0.6,
        }
    }
}

impl Arp {
    pub(crate) fn sanitize(&mut self) {
        let wanted = self.rate;
        let near = |(ticks, _): &(u32, &str)| ticks.abs_diff(wanted);
        if let Some((ticks, _)) = ARP_RATES.iter().min_by_key(|r| near(r)) {
            self.rate = *ticks;
        }
        self.octaves = self.octaves.clamp(1, ARP_MAX_OCTAVES);
        self.gate = if self.gate.is_finite() {
            self.gate.clamp(ARP_MIN_GATE, 1.0)
        } else {
            Self::default().gate
        };
    }

    /// Ticks each note sounds for.
    pub fn note_ticks(&self) -> u32 {
        ((self.rate as f32 * self.gate) as u32).max(1)
    }

    /// Which of `held` notes, lowest first, sounds on a step, and how many
    /// semitones above itself. For the audio thread too: nothing allocated.
    pub fn pick(&self, held: usize, step: u32) -> (usize, u8) {
        let held = held.max(1) as u32;
        let all = held * u32::from(self.octaves.max(1));
        let place = match self.mode {
            ArpMode::Up => step % all,
            ArpMode::Down => all - 1 - step % all,
            ArpMode::UpDown => {
                // The ends are not played twice.
                let round = (2 * all).saturating_sub(2).max(1);
                let at = step % round;
                at.min(round - at)
            }
            ArpMode::Random => scramble(step) % all,
        };
        ((place % held) as usize, (place / held * 12) as u8)
    }

    /// The notes of a pattern `ticks` long as they are heard. Slide notes
    /// are left as they are.
    pub fn spread(&self, notes: &[Note], ticks: u32) -> Vec<Note> {
        let rate = self.rate.max(1);
        // Each note is held from the step nearest its start, for at least one.
        let nearest = |tick: u32| (tick + rate / 2) / rate * rate;
        let mut chord: Vec<(u32, u32, &Note)> = notes
            .iter()
            .filter(|n| !n.slide)
            .map(|n| {
                let from = nearest(n.start);
                let to = nearest(n.start.saturating_add(n.len)).max(from + rate);
                (from, to, n)
            })
            .collect();
        chord.sort_by_key(|(_, _, n)| n.pitch);
        let mut out: Vec<Note> = notes.iter().filter(|n| n.slide).cloned().collect();
        let (mut step, mut last_from) = (0, None);
        for tick in (0..ticks).step_by(rate as usize) {
            let held = chord
                .iter()
                .filter(|(from, to, _)| (*from..*to).contains(&tick));
            let count = held.clone().count();
            // A new chord starts the run again.
            let from = held.clone().map(|(from, _, _)| *from).max();
            if from != last_from {
                (step, last_from) = (0, from);
            }
            let (index, up) = self.pick(count, step);
            if let Some((_, _, note)) = held.clone().nth(index) {
                out.push(Note {
                    start: tick,
                    len: self.note_ticks(),
                    pitch: note.pitch.saturating_add(up).min(127),
                    ..(*note).clone()
                });
            }
            step += 1;
        }
        out
    }
}

/// A number that looks random but is the same each time round.
fn scramble(step: u32) -> u32 {
    let mut x = step.wrapping_add(1).wrapping_mul(0x9E37_79B9);
    x ^= x >> 15;
    x = x.wrapping_mul(0x85EB_CA6B);
    x ^ (x >> 13)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(start: u32, len: u32, pitch: u8) -> Note {
        Note {
            start,
            len,
            pitch,
            vel: 90,
            pan: 0.0,
            slide: false,
        }
    }

    fn played(arp: Arp, notes: &[Note]) -> Vec<(u32, u8)> {
        let spread = arp.spread(notes, TICKS_PER_BAR);
        spread.iter().map(|n| (n.start, n.pitch)).collect()
    }

    fn run(mode: ArpMode, octaves: u8, steps: u32) -> Vec<u8> {
        let arp = Arp {
            mode,
            octaves,
            ..Arp::default()
        };
        let held = [60, 64, 67];
        let pick = |s| arp.pick(3, s);
        (0..steps).map(pick).map(|(i, up)| held[i] + up).collect()
    }

    #[test]
    fn each_mode_runs_its_own_way() {
        assert_eq!(run(ArpMode::Up, 1, 4), [60, 64, 67, 60]);
        assert_eq!(run(ArpMode::Up, 2, 6), [60, 64, 67, 72, 76, 79]);
        assert_eq!(run(ArpMode::Down, 1, 4), [67, 64, 60, 67]);
        assert_eq!(run(ArpMode::UpDown, 1, 6), [60, 64, 67, 64, 60, 64]);
        let random = run(ArpMode::Random, 2, 64);
        assert_eq!(random, run(ArpMode::Random, 2, 64));
        assert!([60, 64, 67, 72, 76, 79].iter().all(|p| random.contains(p)));
        // One note goes nowhere, in any mode.
        for mode in ArpMode::ALL {
            let arp = Arp {
                mode,
                ..Arp::default()
            };
            assert!((0..9).all(|s| arp.pick(1, s) == (0, 0)));
        }
    }

    #[test]
    fn a_chord_becomes_a_run_and_the_next_starts_afresh() {
        let step = TICKS_PER_STEP;
        let chords = [
            note(0, 4 * step, 64),
            note(0, 4 * step, 60),
            note(4 * step + 2, 2 * step, 57),
            note(4 * step, 2 * step, 65),
        ];
        let expected = [(0, 60), (1, 64), (2, 60), (3, 64), (4, 57), (5, 65)];
        let expected = expected.map(|(s, p)| (s * step, p));
        assert_eq!(played(Arp::default(), &chords), expected);
    }

    #[test]
    fn a_note_shorter_than_a_step_is_still_heard_and_slides_are_kept() {
        let mut slide = note(0, 5, 72);
        slide.slide = true;
        let notes = [note(3, 2, 60), slide.clone()];
        let out = Arp::default().spread(&notes, TICKS_PER_BAR);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0], slide);
        assert_eq!((out[1].start, out[1].pitch), (0, 60));
    }

    #[test]
    fn sanitize_picks_a_real_rate() {
        let mut arp = Arp {
            rate: 0,
            octaves: 0,
            gate: f32::NAN,
            ..Arp::default()
        };
        arp.sanitize();
        assert_eq!((arp.rate, arp.octaves), (TICKS_PER_STEP / 3, 1));
        assert_eq!(arp.gate, Arp::default().gate);
        assert!(ARP_RATES
            .iter()
            .all(|(t, _)| TICKS_PER_BAR.is_multiple_of(*t)));
    }
}
