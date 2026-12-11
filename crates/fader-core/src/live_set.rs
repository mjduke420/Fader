//! Live mode's two decks, as on a DJ controller. Each deck has eight pads,
//! each holding a pattern; pressing a pad plays that whole pattern (every
//! channel in it) on the deck from the next launch line (a beat, a bar or a
//! phrase). Each deck has its own filter, delay and reverb sends and volume,
//! and the crossfader blends the two.

use crate::model::Project;
use crate::{PPQ, TICKS_PER_BAR};
use serde::{Deserialize, Serialize};

pub const DECK_COUNT: usize = 2;
pub const DECK_PADS: usize = 8;

/// When a launched pattern takes over.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LaunchGrid {
    Beat,
    #[default]
    Bar,
    TwoBars,
    FourBars,
    /// Eight bars, the usual length of a phrase in dance music.
    Phrase,
}

impl LaunchGrid {
    pub const ALL: [LaunchGrid; 5] = [
        LaunchGrid::Beat,
        LaunchGrid::Bar,
        LaunchGrid::TwoBars,
        LaunchGrid::FourBars,
        LaunchGrid::Phrase,
    ];

    pub fn ticks(self) -> u32 {
        match self {
            LaunchGrid::Beat => PPQ,
            LaunchGrid::Bar => TICKS_PER_BAR,
            LaunchGrid::TwoBars => TICKS_PER_BAR * 2,
            LaunchGrid::FourBars => TICKS_PER_BAR * 4,
            LaunchGrid::Phrase => TICKS_PER_BAR * 8,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            LaunchGrid::Beat => "Beat",
            LaunchGrid::Bar => "Bar",
            LaunchGrid::TwoBars => "2 bars",
            LaunchGrid::FourBars => "4 bars",
            LaunchGrid::Phrase => "Phrase (8)",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Deck {
    /// The pattern on each pad, if any.
    pub pads: [Option<usize>; DECK_PADS],
    /// Pads that play their pattern once and then go back to the loop that
    /// was playing, instead of looping.
    pub one_shot: [bool; DECK_PADS],
    /// The deck's volume, 0 to 1, before the crossfader.
    pub volume: f32,
    /// -1 is a low-pass all the way down, 0 no filter, 1 a high-pass all the way up.
    pub filter: f32,
    /// How much of the deck goes to its delay and its reverb, 0 to 1.
    pub delay: f32,
    pub reverb: f32,
}

impl Default for Deck {
    fn default() -> Self {
        Self {
            pads: [None; DECK_PADS],
            one_shot: [false; DECK_PADS],
            volume: 1.0,
            filter: 0.0,
            delay: 0.0,
            reverb: 0.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LiveSet {
    pub decks: [Deck; DECK_COUNT],
    pub grid: LaunchGrid,
    /// 0 is all deck A, 1 all deck B.
    pub crossfade: f32,
}

impl Default for LiveSet {
    fn default() -> Self {
        Self {
            decks: [Deck::default(), Deck::default()],
            grid: LaunchGrid::Bar,
            crossfade: 0.5,
        }
    }
}

impl LiveSet {
    /// A pattern was deleted: pads holding it go empty and pads holding a
    /// later one follow it down, so every pad keeps its pattern.
    pub fn pattern_removed(&mut self, index: usize) {
        for deck in &mut self.decks {
            for (pad, once) in deck.pads.iter_mut().zip(deck.one_shot.iter_mut()) {
                *pad = match *pad {
                    Some(p) if p == index => None,
                    Some(p) if p > index => Some(p - 1),
                    other => other,
                };
                // An empty pad starts as a loop again.
                *once &= pad.is_some();
            }
        }
    }

    /// Makes a loaded set safe to use: pads only hold patterns that exist
    /// and every level is a finite number in its range.
    pub fn sanitize(&mut self, patterns: usize) {
        for deck in &mut self.decks {
            for pad in &mut deck.pads {
                *pad = pad.filter(|&p| p < patterns);
            }
            deck.volume = finite_in(deck.volume, 0.0, 1.0, 1.0);
            deck.filter = finite_in(deck.filter, -1.0, 1.0, 0.0);
            deck.delay = finite_in(deck.delay, 0.0, 1.0, 0.0);
            deck.reverb = finite_in(deck.reverb, 0.0, 1.0, 0.0);
        }
        self.crossfade = finite_in(self.crossfade, 0.0, 1.0, 0.5);
    }
}

/// `value` kept within `lo..=hi`, or `fallback` when it is not a number.
fn finite_in(value: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(lo, hi)
    } else {
        fallback
    }
}

/// Which deck and which of its pads a controller pad is. The controller's
/// sixteen pads are numbered top row first, eight to a row; its left half
/// (pads 1-4 over 9-12) is deck A and its right half (5-8 over 13-16) deck
/// B, laid out like the decks on screen: each deck's top row is its pads 1
/// to 4, its bottom row 5 to 8.
pub fn controller_pad(pad: usize) -> (usize, usize) {
    const PER_ROW: usize = 8;
    const PER_DECK_ROW: usize = DECK_PADS / 2;
    let (row, column) = (pad / PER_ROW, pad % PER_ROW);
    let deck = (column / PER_DECK_ROW).min(DECK_COUNT - 1);
    (deck, row * PER_DECK_ROW + column % PER_DECK_ROW)
}

/// The controller pad for a deck's pad: the opposite of `controller_pad`.
pub fn pad_on_controller(deck: usize, slot: usize) -> usize {
    const PER_ROW: usize = 8;
    const PER_DECK_ROW: usize = DECK_PADS / 2;
    let (row, column) = (slot / PER_DECK_ROW, slot % PER_DECK_ROW);
    row * PER_ROW + deck * PER_DECK_ROW + column
}

/// The gains the crossfader gives decks A and B. Equal power, so the blend
/// keeps its loudness through the middle: both decks sit at about 0.71 there.
pub fn crossfade_gains(position: f32) -> [f32; DECK_COUNT] {
    let angle = position.clamp(0.0, 1.0) * std::f32::consts::FRAC_PI_2;
    [angle.cos(), angle.sin()]
}

/// Pads for a deck nobody has set up yet: the first patterns with any
/// notes, in order.
pub fn suggested_pads(project: &Project) -> [Option<usize>; DECK_PADS] {
    let mut found = project
        .patterns
        .iter()
        .enumerate()
        .filter(|(_, pattern)| pattern.notes.iter().any(|notes| !notes.is_empty()))
        .map(|(index, _)| index);
    std::array::from_fn(|_| found.next())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Channel;

    /// Two channels. Pattern 0 has both, pattern 1 is empty, pattern 2 only
    /// the second.
    fn project() -> Project {
        let mut p = Project::new();
        p.add_channel(Channel::sampler("Kick", None));
        p.add_channel(Channel::sampler("Snare", None));
        p.toggle_step(0, 0, 0);
        p.toggle_step(0, 1, 4);
        p.add_pattern();
        let third = p.add_pattern();
        p.toggle_step(third, 1, 0);
        p
    }

    #[test]
    fn the_controller_left_half_is_deck_a_and_the_right_half_deck_b() {
        // Pads 1-4 and 9-12 (counting from 1) are deck A's top and bottom rows.
        assert_eq!(controller_pad(0), (0, 0));
        assert_eq!(controller_pad(3), (0, 3));
        assert_eq!(controller_pad(8), (0, 4));
        assert_eq!(controller_pad(11), (0, 7));
        // Pads 5-8 and 13-16 are deck B's.
        assert_eq!(controller_pad(4), (1, 0));
        assert_eq!(controller_pad(7), (1, 3));
        assert_eq!(controller_pad(12), (1, 4));
        assert_eq!(controller_pad(15), (1, 7));
        for pad in 0..16 {
            let (deck, slot) = controller_pad(pad);
            assert_eq!(pad_on_controller(deck, slot), pad);
        }
    }

    #[test]
    fn suggested_pads_are_the_patterns_with_notes() {
        let pads = suggested_pads(&project());
        assert_eq!(&pads[..3], &[Some(0), Some(2), None]);
    }

    #[test]
    fn deleting_a_pattern_clears_its_pads_and_keeps_the_others_on_theirs() {
        let mut p = project();
        p.live.decks[0].pads[..3].copy_from_slice(&[Some(0), Some(1), Some(2)]);
        p.live.decks[0].one_shot[1] = true;
        p.live.decks[0].one_shot[2] = true;
        p.remove_pattern(1);
        assert_eq!(&p.live.decks[0].pads[..3], &[Some(0), None, Some(1)]);
        assert_eq!(&p.live.decks[0].one_shot[..3], &[false, false, true]);
    }

    #[test]
    fn sanitize_drops_missing_patterns_and_fixes_levels() {
        let mut set = LiveSet::default();
        set.decks[0].pads[0] = Some(7);
        set.decks[1].volume = f32::NAN;
        set.decks[1].filter = -9.0;
        set.crossfade = f32::INFINITY;
        set.sanitize(2);
        assert_eq!(set.decks[0].pads[0], None);
        assert_eq!(set.decks[1].volume, 1.0);
        assert_eq!(set.decks[1].filter, -1.0);
        assert_eq!(set.crossfade, 0.5);
    }

    #[test]
    fn the_crossfader_keeps_loudness_through_the_middle() {
        let [a, b] = crossfade_gains(0.0);
        assert!((a - 1.0).abs() < 1e-6 && b.abs() < 1e-6);
        let [a, b] = crossfade_gains(1.0);
        assert!(a.abs() < 1e-6 && (b - 1.0).abs() < 1e-6);
        let [a, b] = crossfade_gains(0.5);
        assert!((a * a + b * b - 1.0).abs() < 1e-5, "equal power");
        assert_eq!(crossfade_gains(-3.0), crossfade_gains(0.0));
    }

    #[test]
    fn launch_grids_count_in_ticks() {
        assert_eq!(LaunchGrid::Beat.ticks(), PPQ);
        assert_eq!(LaunchGrid::Bar.ticks(), TICKS_PER_BAR);
        assert_eq!(LaunchGrid::Phrase.ticks(), TICKS_PER_BAR * 8);
    }

    #[test]
    fn sets_saved_with_an_insert_per_deck_still_load() {
        let old = r#"{"decks":[{"track":1,"pads":[0,null,null,null,null,null,null,null],"volume":0.5},
            {"track":2,"pads":[null,null,null,null,null,null,null,null],"volume":1.0}],
            "grid":"Bar","crossfade":0.3}"#;
        let set: LiveSet = serde_json::from_str(old).unwrap();
        assert_eq!(set.decks[0].pads[0], Some(0));
        assert_eq!(set.decks[0].volume, 0.5);
        assert_eq!(set.decks[0].filter, 0.0);
        assert_eq!(set.decks[0].one_shot, [false; DECK_PADS], "pads loop");
    }

    #[test]
    fn projects_saved_before_live_sets_load_with_the_default() {
        let mut p = project();
        p.live.crossfade = 0.2;
        let mut json: serde_json::Value = serde_json::to_value(&p).unwrap();
        json.as_object_mut().unwrap().remove("live");
        let back: Project = serde_json::from_value(json).unwrap();
        assert_eq!(back.live, LiveSet::default());
    }
}
