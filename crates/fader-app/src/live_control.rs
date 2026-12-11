//! What live mode's decks do, apart from drawing them: launching a pad's
//! pattern on its deck, the FLkey's knobs and mod strip, keeping the engine's
//! launch grid and deck gains in step, and the pad lights.

use crate::app::FaderApp;
use fader_core::live_set::{crossfade_gains, launch_plan, suggested_pads, DECK_COUNT, DECK_PADS};
use fader_engine::{Command, Queued};
use fader_midi::{LivePad, MidiMap, PAD_COUNT};

/// The FLkey's knobs send control changes 21 to 28; 1 to 4 drive deck A,
/// 5 to 8 deck B.
const FIRST_KNOB: u8 = 21;
const KNOBS_PER_DECK: u8 = 4;
/// The modulation strip, which works the crossfader in live mode.
const MOD_STRIP: u8 = 1;
const CUTOFF_RANGE: (f32, f32) = (40.0, 18_000.0);

/// What was last sent to the engine, so it hears only about changes.
#[derive(Clone, Copy, PartialEq)]
pub struct Sent {
    grid: u32,
    gains: [(usize, f32); DECK_COUNT],
}

/// Plays a pad's pattern on its deck from the next launch line. An empty
/// pad does nothing but say how to fill it.
pub fn press(app: &mut FaderApp, deck: usize, pad: usize) {
    let Some(set_deck) = app.project.live.decks.get(deck) else {
        return;
    };
    let Some(pattern) = set_deck.pads.get(pad).copied().flatten() else {
        app.view.status = "Right-click a pad to put a pattern on it".to_string();
        return;
    };
    if pattern >= app.project.patterns.len() {
        return;
    }
    for (channel, plays) in launch_plan(&app.project, set_deck, pattern) {
        app.send(Command::Launch {
            channel,
            pattern: plays,
        });
    }
    app.view.pattern = pattern;
}

/// Stops one deck's channels at the next launch line.
pub fn stop_deck(app: &mut FaderApp, deck: usize) {
    let Some(set_deck) = app.project.live.decks.get(deck) else {
        return;
    };
    for channel in fader_core::live_set::deck_channels(&app.project, set_deck) {
        app.send(Command::Launch {
            channel,
            pattern: None,
        });
    }
}

/// The pattern a deck is playing and the one waiting to take over, read
/// from its channels.
pub fn deck_state(app: &FaderApp, deck: usize) -> (Option<usize>, Option<usize>) {
    let Some(set_deck) = app.project.live.decks.get(deck) else {
        return (None, None);
    };
    let live = &app.shared.live;
    let channels = fader_core::live_set::deck_channels(&app.project, set_deck);
    let playing = channels.iter().find_map(|&c| live.playing(c));
    let queued = channels.iter().find_map(|&c| match live.queued(c) {
        Queued::Play(pattern) => Some(pattern),
        _ => None,
    });
    (playing, queued)
}

/// The colour a pattern shows on a deck's pads: that of the deck's first
/// channel with notes in it, or of the pattern's first channel overall.
pub fn pattern_place(app: &FaderApp, deck: usize, pattern: usize) -> usize {
    let project = &app.project;
    let on_deck = project.live.decks.get(deck).and_then(|set_deck| {
        let notes = project.patterns.get(pattern)?;
        fader_core::live_set::deck_channels(project, set_deck)
            .into_iter()
            .find(|&c| !notes.notes(c).is_empty())
    });
    on_deck
        .or_else(|| project.pattern_channel(pattern))
        .map_or(pattern, |channel| project.channel_colour(channel))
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
        let place = pattern_place(app, deck, pattern);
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
    set_deck_knob(app, deck, knob % KNOBS_PER_DECK, amount);
    true
}

/// Sets one of a deck's four knobs (filter, delay, reverb, volume) from 0 to 1.
pub fn set_deck_knob(app: &mut FaderApp, deck: usize, knob: u8, amount: f32) {
    let Some(set_deck) = app.project.live.decks.get_mut(deck) else {
        return;
    };
    if knob == 3 {
        set_deck.volume = amount;
        return;
    }
    let track = set_deck.track;
    let Some(fx) = app.project.mixer.get_mut(track).map(|t| &mut t.fx) else {
        return;
    };
    match knob {
        0 => {
            // Fully open is no filter at all.
            fx.filter.on = amount < 1.0;
            fx.filter.cutoff = CUTOFF_RANGE.0 * (CUTOFF_RANGE.1 / CUTOFF_RANGE.0).powf(amount);
        }
        1 => {
            fx.delay.on = amount > 0.0;
            fx.delay.mix = amount;
        }
        _ => {
            fx.reverb.on = amount > 0.0;
            fx.reverb.mix = amount;
        }
    }
}

/// Where a deck's knob sits, 0 to 1, read back from the insert it drives.
pub fn deck_knob(app: &FaderApp, deck: usize, knob: u8) -> f32 {
    let set_deck = &app.project.live.decks[deck];
    if knob == 3 {
        return set_deck.volume;
    }
    let Some(fx) = app.project.mixer.get(set_deck.track).map(|t| &t.fx) else {
        return 0.0;
    };
    match knob {
        0 if !fx.filter.on => 1.0,
        0 => (fx.filter.cutoff / CUTOFF_RANGE.0).ln() / (CUTOFF_RANGE.1 / CUTOFF_RANGE.0).ln(),
        1 if fx.delay.on => fx.delay.mix,
        2 if fx.reverb.on => fx.reverb.mix,
        _ => 0.0,
    }
}

/// Fills the pads of a deck nobody has set up with the patterns it plays in.
pub fn fill_empty_decks(app: &mut FaderApp) {
    for deck in 0..DECK_COUNT {
        if app.project.live.decks[deck]
            .pads
            .iter()
            .all(Option::is_none)
        {
            let pads = suggested_pads(&app.project, &app.project.live.decks[deck]);
            app.project.live.decks[deck].pads = pads;
        }
    }
}

/// Tells the engine the launch grid and each deck's gain (its volume times
/// the crossfader) when they change, and the pads whether live mode is on.
pub fn sync(app: &mut FaderApp) {
    app.pads.set_live(app.view.live);
    let set = &app.project.live;
    let fade = crossfade_gains(set.crossfade);
    let sent = Sent {
        grid: set.grid.ticks(),
        gains: std::array::from_fn(|d| (set.decks[d].track, set.decks[d].volume * fade[d])),
    };
    if app.live_sent == Some(sent) {
        return;
    }
    let mut all_sent = true;
    if let Some(old) = app.live_sent {
        // A deck moved to another insert: the one it left plays as normal.
        for (track, _) in old.gains {
            if sent.gains.iter().all(|(t, _)| *t != track) {
                all_sent &= app.try_send(Command::SetDeckGain { track, gain: 1.0 });
            }
        }
    }
    all_sent &= app.try_send(Command::SetLaunchGrid(sent.grid));
    for (track, gain) in sent.gains {
        all_sent &= app.try_send(Command::SetDeckGain { track, gain });
    }
    // Anything the engine missed is sent again next frame.
    if all_sent {
        app.live_sent = Some(sent);
    }
}
