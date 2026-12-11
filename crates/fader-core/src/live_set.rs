//! Live mode's two decks, as on a DJ controller. Each deck is a mixer
//! insert: the rack channels routed to it make up the deck. A deck has eight
//! pads, each holding a pattern; pressing a pad plays that pattern on the
//! deck's channels from the next launch line (a beat, a bar or a phrase), and
//! the crossfader blends the two decks.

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
pub struct Deck {
    /// The mixer insert whose channels make up the deck.
    pub track: usize,
    /// The pattern on each pad, if any.
    pub pads: [Option<usize>; DECK_PADS],
    /// The deck's volume, 0 to 1, before the crossfader.
    pub volume: f32,
}

impl Deck {
    fn new(track: usize) -> Self {
        Self {
            track,
            pads: [None; DECK_PADS],
            volume: 1.0,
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
    /// Deck A on insert 1, deck B on insert 2, crossfader in the middle.
    fn default() -> Self {
        Self {
            decks: [Deck::new(1), Deck::new(2)],
            grid: LaunchGrid::Bar,
            crossfade: 0.5,
        }
    }
}

impl LiveSet {
    /// A pattern was deleted: pads holding it go empty and pads holding a
    /// later one follow it down, so every pad keeps its pattern.
    pub fn pattern_removed(&mut self, index: usize) {
        for pad in self.decks.iter_mut().flat_map(|d| d.pads.iter_mut()) {
            *pad = match *pad {
                Some(p) if p == index => None,
                Some(p) if p > index => Some(p - 1),
                other => other,
            };
        }
    }

    /// Makes a loaded set safe to use: pads only hold patterns that exist,
    /// each deck is a real insert (never the master, never both decks the
    /// same one when there is a choice), and levels are finite.
    pub fn sanitize(&mut self, patterns: usize, mixer_tracks: usize) {
        let inserts = mixer_tracks.saturating_sub(1).max(1);
        for (place, deck) in self.decks.iter_mut().enumerate() {
            for pad in &mut deck.pads {
                *pad = pad.filter(|&p| p < patterns);
            }
            if deck.track == 0 || deck.track >= mixer_tracks {
                deck.track = 1 + place % inserts;
            }
            deck.volume = finite_in_unit(deck.volume, 1.0);
        }
        if self.decks[0].track == self.decks[1].track && inserts > 1 {
            self.decks[1].track = 1 + self.decks[0].track % inserts;
        }
        self.crossfade = finite_in_unit(self.crossfade, 0.5);
    }
}

/// `value` kept within 0 to 1, or `fallback` when it is not a number.
fn finite_in_unit(value: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        fallback
    }
}

/// The gains the crossfader gives decks A and B. Equal power, so the blend
/// keeps its loudness through the middle: both decks sit at about 0.71 there.
pub fn crossfade_gains(position: f32) -> [f32; DECK_COUNT] {
    let angle = position.clamp(0.0, 1.0) * std::f32::consts::FRAC_PI_2;
    [angle.cos(), angle.sin()]
}

/// The rack channels routed to a deck's insert.
pub fn deck_channels(project: &Project, deck: &Deck) -> Vec<usize> {
    project
        .channels
        .iter()
        .enumerate()
        .filter(|(_, channel)| channel.mixer_track == deck.track)
        .map(|(index, _)| index)
        .collect()
}

/// What pressing a pad does to each of the deck's channels: play the
/// pattern where it has notes for the channel, stop the channel where not.
pub fn launch_plan(project: &Project, deck: &Deck, pattern: usize) -> Vec<(usize, Option<usize>)> {
    let Some(notes) = project.patterns.get(pattern) else {
        return Vec::new();
    };
    deck_channels(project, deck)
        .into_iter()
        .map(|channel| {
            let plays = !notes.notes(channel).is_empty();
            (channel, plays.then_some(pattern))
        })
        .collect()
}

/// Pads for a deck nobody has set up yet: the first patterns with notes for
/// any of its channels, in order.
pub fn suggested_pads(project: &Project, deck: &Deck) -> [Option<usize>; DECK_PADS] {
    let channels = deck_channels(project, deck);
    let mut found = project
        .patterns
        .iter()
        .enumerate()
        .filter(|(_, pattern)| channels.iter().any(|&c| !pattern.notes(c).is_empty()))
        .map(|(index, _)| index);
    std::array::from_fn(|_| found.next())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Channel;

    /// Kick and snare on insert 1 (deck A), a synth on insert 2 (deck B).
    /// Pattern 0 has kick and synth, pattern 1 only the snare.
    fn project() -> Project {
        let mut p = Project::new();
        for (name, track) in [("Kick", 1), ("Snare", 1), ("Synth", 2)] {
            p.add_channel(Channel::sampler(name, None));
            p.channels.last_mut().unwrap().mixer_track = track;
        }
        p.toggle_step(0, 0, 0);
        p.toggle_step(0, 2, 0);
        let second = p.add_pattern();
        p.toggle_step(second, 1, 4);
        p
    }

    #[test]
    fn a_deck_is_the_channels_routed_to_its_insert() {
        let p = project();
        let set = LiveSet::default();
        assert_eq!(deck_channels(&p, &set.decks[0]), vec![0, 1]);
        assert_eq!(deck_channels(&p, &set.decks[1]), vec![2]);
    }

    #[test]
    fn a_pad_plays_its_pattern_where_it_has_notes_and_stops_the_rest() {
        let p = project();
        let deck = &LiveSet::default().decks[0];
        assert_eq!(launch_plan(&p, deck, 0), vec![(0, Some(0)), (1, None)]);
        assert_eq!(launch_plan(&p, deck, 1), vec![(0, None), (1, Some(1))]);
        assert!(launch_plan(&p, deck, 9).is_empty(), "no such pattern");
    }

    #[test]
    fn suggested_pads_are_the_patterns_the_deck_plays_in() {
        let p = project();
        let set = LiveSet::default();
        let a = suggested_pads(&p, &set.decks[0]);
        assert_eq!(&a[..3], &[Some(0), Some(1), None]);
        let b = suggested_pads(&p, &set.decks[1]);
        assert_eq!(&b[..2], &[Some(0), None]);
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
    fn deleting_a_pattern_clears_its_pads_and_keeps_the_others_on_theirs() {
        let mut p = project();
        let third = p.add_pattern();
        p.live.decks[0].pads[..3].copy_from_slice(&[Some(0), Some(1), Some(third)]);
        p.remove_pattern(1);
        assert_eq!(&p.live.decks[0].pads[..3], &[Some(0), None, Some(1)]);
    }

    #[test]
    fn sanitize_drops_missing_patterns_and_fixes_inserts_and_levels() {
        let mut set = LiveSet::default();
        set.decks[0].pads[0] = Some(7);
        set.decks[0].track = 40;
        set.decks[1].track = 0;
        set.decks[1].volume = f32::NAN;
        set.crossfade = f32::INFINITY;
        set.sanitize(2, 9);
        assert_eq!(set.decks[0].pads[0], None);
        assert!((1..9).contains(&set.decks[0].track));
        assert!((1..9).contains(&set.decks[1].track));
        assert_ne!(set.decks[0].track, set.decks[1].track, "decks stay apart");
        assert_eq!(set.decks[1].volume, 1.0);
        assert_eq!(set.crossfade, 0.5);
    }

    #[test]
    fn launch_grids_count_in_ticks() {
        assert_eq!(LaunchGrid::Beat.ticks(), PPQ);
        assert_eq!(LaunchGrid::Bar.ticks(), TICKS_PER_BAR);
        assert_eq!(LaunchGrid::Phrase.ticks(), TICKS_PER_BAR * 8);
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
