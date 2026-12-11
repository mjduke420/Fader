//! What live mode's decks do, apart from drawing them: launching a pad's
//! whole pattern on its deck, the FLkey's knobs and mod strip, keeping the
//! engine's launch grid and deck mixes in step, and the pad lights.

use crate::app::FaderApp;
use fader_core::live_set::{crossfade_gains, suggested_pads, DECK_COUNT, DECK_PADS};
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
    app.send(Command::Launch {
        deck,
        pattern: Some(pattern),
    });
    app.view.pattern = pattern;
}

/// Stops one deck at the next launch line.
pub fn stop_deck(app: &mut FaderApp, deck: usize) {
    app.send(Command::Launch {
        deck,
        pattern: None,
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

/// Each FLkey pad in live mode: top row deck A, bottom row deck B.
pub fn pad_states(app: &FaderApp) -> [LivePad; PAD_COUNT] {
    let states: [(Option<usize>, Option<usize>); DECK_COUNT] =
        std::array::from_fn(|deck| deck_state(app, deck));
    std::array::from_fn(|pad| {
        let (deck, slot) = (pad / DECK_PADS, pad % DECK_PADS);
        let Some(pattern) = app.project.live.decks[deck].pads[slot] else {
            return LivePad::Empty;
        };
        let place = pattern_place(app, pattern);
        let (playing, queued) = states[deck];
        if queued == Some(pattern) {
            LivePad::Queued(place)
        } else if playing == Some(pattern) {
            LivePad::Playing(place)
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
