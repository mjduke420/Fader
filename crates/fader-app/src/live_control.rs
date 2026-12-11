//! What live mode's decks do, apart from drawing them: launching a pad's
//! whole pattern on its deck, the FLkey's knobs and mod strip, keeping the
//! engine's launch grid and deck mixes in step, and the pad lights.

use crate::app::FaderApp;
use fader_core::live_set::{controller_pad, crossfade_gains, suggested_pads, DECK_COUNT};
use fader_engine::{Command, DeckMix, Queued};
use fader_midi::{LivePad, MidiMap, PAD_COUNT};

/// The FLkey's knobs send control changes 21 to 28; 1 to 4 drive deck A,
/// 5 to 8 deck B.
const FIRST_KNOB: u8 = 21;
const KNOBS_PER_DECK: u8 = 4;
/// The modulation strip, which works the crossfader in live mode.
const MOD_STRIP: u8 = 1;

/// A deck's knobs, in the order they sit on screen and on the FLkey.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeckKnob {
    Filter,
    Delay,
    Reverb,
    Volume,
}

impl DeckKnob {
    pub const ALL: [DeckKnob; 4] = [
        DeckKnob::Filter,
        DeckKnob::Delay,
        DeckKnob::Reverb,
        DeckKnob::Volume,
    ];

    pub fn label(self) -> &'static str {
        match self {
            DeckKnob::Filter => "Filter",
            DeckKnob::Delay => "Delay",
            DeckKnob::Reverb => "Reverb",
            DeckKnob::Volume => "Volume",
        }
    }
}

/// What was last sent to the engine, so it hears only about changes.
#[derive(Clone, Copy, PartialEq)]
pub struct Sent {
    grid: u32,
    mixes: [DeckMix; DECK_COUNT],
}

/// Plays a pad's pattern on its deck from the next launch line. An empty
/// pad does nothing but say how to fill it.
pub fn press(app: &mut FaderApp, deck: usize, pad: usize) {
    let Some(pattern) = app
        .project
        .live
        .decks
        .get(deck)
        .and_then(|d| d.pads.get(pad).copied().flatten())
    else {
        app.view.status = "Right-click a pad to put a pattern on it".to_string();
        return;
    };
    if pattern >= app.project.patterns.len() {
        return;
    }
    let (playing, queued) = deck_state(app, deck);
    if playing == Some(pattern) && queued.is_none() {
        // The playing pad pressed again stops the deck at the next line.
        stop_deck(app, deck);
        return;
    }
    let one_shot = app.project.live.decks[deck].one_shot[pad];
    app.send(Command::Launch {
        deck,
        pattern: Some(pattern),
        one_shot,
    });
    app.view.pattern = pattern;
}

/// Switches a pad between looping its pattern and playing it once.
pub fn toggle_one_shot(app: &mut FaderApp, deck: usize, pad: usize) {
    let Some(set_deck) = app.project.live.decks.get_mut(deck) else {
        return;
    };
    let (Some(once), Some(held)) = (set_deck.one_shot.get_mut(pad), set_deck.pads.get(pad)) else {
        return;
    };
    if held.is_none() {
        app.view.status = "Put a pattern on the pad first".to_string();
        return;
    }
    *once = !*once;
    let what = if *once {
        "plays once, then back to the loop"
    } else {
        "loops"
    };
    let side = ["A", "B"][deck];
    app.view.status = format!("Deck {side}, pad {} {what}", pad + 1);
}

/// Stops one deck at the next launch line.
pub fn stop_deck(app: &mut FaderApp, deck: usize) {
    app.send(Command::Launch {
        deck,
        pattern: None,
        one_shot: false,
    });
}

/// The pattern a deck is playing and the one waiting to take over.
pub fn deck_state(app: &FaderApp, deck: usize) -> (Option<usize>, Option<usize>) {
    let live = &app.shared.live;
    let queued = match live.queued(deck) {
        Queued::Play(pattern) => Some(pattern),
        _ => None,
    };
    (live.playing(deck), queued)
}

/// The colour a pattern shows on pads: that of its first channel.
pub fn pattern_place(app: &FaderApp, pattern: usize) -> usize {
    app.project
        .pattern_channel(pattern)
        .map_or(pattern, |channel| app.project.channel_colour(channel))
}

/// Each FLkey pad in live mode: the left half deck A, the right half deck B.
pub fn pad_states(app: &FaderApp) -> [LivePad; PAD_COUNT] {
    let states: [(Option<usize>, Option<usize>); DECK_COUNT] =
        std::array::from_fn(|deck| deck_state(app, deck));
    if app.view.browsing {
        // Loading: every pad blinks in the colour of the pattern it would take.
        let place = pattern_place(app, app.view.live_browse);
        return [LivePad::Queued(place); PAD_COUNT];
    }
    std::array::from_fn(|pad| {
        let (deck, slot) = controller_pad(pad);
        let Some(pattern) = app.project.live.decks[deck].pads[slot] else {
            return LivePad::Empty;
        };
        let place = pattern_place(app, pattern);
        let (playing, queued) = states[deck];
        if queued == Some(pattern) {
            LivePad::Queued(place)
        } else if playing == Some(pattern) {
            LivePad::Playing(place)
        } else if app.project.live.decks[deck].one_shot[slot] {
            LivePad::AssignedOnce(place)
        } else {
            LivePad::Assigned(place)
        }
    })
}

/// Handles a knob or the mod strip in live mode. Returns whether the
/// message was one of them.
pub fn controller(app: &mut FaderApp, message: [u8; 3]) -> bool {
    let Some((source, value)) = MidiMap::control_change(message) else {
        return false;
    };
    let amount = f32::from(value) / 127.0;
    if source.cc == MOD_STRIP {
        app.project.live.crossfade = amount;
        return true;
    }
    let knob = source.cc.wrapping_sub(FIRST_KNOB);
    if knob >= KNOBS_PER_DECK * DECK_COUNT as u8 {
        return false;
    }
    let deck = usize::from(knob / KNOBS_PER_DECK);
    let which = DeckKnob::ALL[usize::from(knob % KNOBS_PER_DECK)];
    set_deck_knob(app, deck, which, amount);
    true
}

/// Sets one of a deck's knobs from 0 to 1 (the filter's middle is off).
pub fn set_deck_knob(app: &mut FaderApp, deck: usize, knob: DeckKnob, amount: f32) {
    let Some(set_deck) = app.project.live.decks.get_mut(deck) else {
        return;
    };
    let amount = amount.clamp(0.0, 1.0);
    match knob {
        DeckKnob::Filter => set_deck.filter = amount * 2.0 - 1.0,
        DeckKnob::Delay => set_deck.delay = amount,
        DeckKnob::Reverb => set_deck.reverb = amount,
        DeckKnob::Volume => set_deck.volume = amount,
    }
}

/// Where a deck's knob sits, 0 to 1.
pub fn deck_knob(app: &FaderApp, deck: usize, knob: DeckKnob) -> f32 {
    let set_deck = &app.project.live.decks[deck];
    match knob {
        DeckKnob::Filter => (set_deck.filter + 1.0) / 2.0,
        DeckKnob::Delay => set_deck.delay,
        DeckKnob::Reverb => set_deck.reverb,
        DeckKnob::Volume => set_deck.volume,
    }
}

/// Fills the pads of a deck nobody has set up with the patterns that have
/// notes in them.
pub fn fill_empty_decks(app: &mut FaderApp) {
    for deck in 0..DECK_COUNT {
        if app.project.live.decks[deck]
            .pads
            .iter()
            .all(Option::is_none)
        {
            app.project.live.decks[deck].pads = suggested_pads(&app.project);
        }
    }
}

/// How the engine should mix each deck, from its knobs and the crossfader.
fn deck_mixes(app: &FaderApp) -> [DeckMix; DECK_COUNT] {
    let set = &app.project.live;
    let fade = crossfade_gains(set.crossfade);
    std::array::from_fn(|deck| {
        let d = &set.decks[deck];
        DeckMix {
            gain: d.volume * fade[deck],
            filter: d.filter,
            delay: d.delay,
            reverb: d.reverb,
        }
    })
}

/// Tells the engine the launch grid and each deck's mix when they change,
/// and the pads whether live mode is on. Anything the engine could not take
/// is sent again next frame.
pub fn sync(app: &mut FaderApp) {
    app.pads.set_live(app.view.live);
    let sent = Sent {
        grid: app.project.live.grid.ticks(),
        mixes: deck_mixes(app),
    };
    if app.live_sent == Some(sent) {
        return;
    }
    let mut all_sent = app.try_send(Command::SetLaunchGrid(sent.grid));
    for (deck, mix) in sent.mixes.into_iter().enumerate() {
        all_sent &= app.try_send(Command::SetDeckMix { deck, mix });
    }
    if all_sent {
        app.live_sent = Some(sent);
    }
}

/// A highlight `delta` places on in a list of `len`, stopping at the ends.
pub fn stepped(current: usize, delta: i32, len: usize) -> usize {
    let last = len.saturating_sub(1) as i64;
    (current as i64 + i64::from(delta)).clamp(0, last.max(0)) as usize
}

/// Live mode's Record button: starts or ends loading patterns onto pads.
pub fn toggle_loading(app: &mut FaderApp) {
    app.view.browsing = !app.view.browsing;
    app.view.status = if app.view.browsing {
        "Loading: choose a pattern with the channel rack buttons, then press a pad".to_string()
    } else {
        "Pads launch patterns".to_string()
    };
}

/// Moves the pattern list's highlight up (-1) or down (1).
pub fn browse(app: &mut FaderApp, delta: i32) {
    let patterns = app.project.patterns.len();
    app.view.live_browse = stepped(app.view.live_browse, delta, patterns);
    app.view.live_browse_moved = true;
}

/// A controller pad was pressed: while loading it takes the highlighted
/// pattern, with Shift held it switches between loop and one-shot, and
/// otherwise it launches its own (or stops it, if it is playing).
pub fn pad_pressed(app: &mut FaderApp, pad: usize, shift: bool) {
    let (deck, slot) = controller_pad(pad);
    if shift && !app.view.browsing {
        toggle_one_shot(app, deck, slot);
        return;
    }
    deck_pad_pressed(app, deck, slot);
}

/// A deck's pad was pressed, on the controller or on screen.
pub fn deck_pad_pressed(app: &mut FaderApp, deck: usize, slot: usize) {
    if !app.view.browsing {
        press(app, deck, slot);
        return;
    }
    let pattern = app.view.live_browse;
    let Some(name) = app.project.patterns.get(pattern).map(|p| p.name.clone()) else {
        return;
    };
    let Some(pad) = app
        .project
        .live
        .decks
        .get_mut(deck)
        .and_then(|d| d.pads.get_mut(slot))
    else {
        return;
    };
    *pad = Some(pattern);
    // One pattern loaded; the pads launch again.
    app.view.browsing = false;
    let side = ["A", "B"][deck];
    app.view.status = format!("{name} is on deck {side}, pad {}", slot + 1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browsing_stops_at_both_ends_of_the_list() {
        assert_eq!(stepped(0, -1, 5), 0);
        assert_eq!(stepped(2, 1, 5), 3);
        assert_eq!(stepped(4, 1, 5), 4);
        assert_eq!(stepped(3, -1, 0), 0, "an empty list stays at the top");
    }
}
