//! The sixteen pads of a pad controller and what they do in each pad mode.
//!
//! Pads are numbered 0 to 15, left to right, top row first. Holding Shift
//! and pressing one of the first three pads picks the mode.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

pub const PAD_COUNT: usize = 16;

/// Notes the pads send on MIDI channel 10 when the controller runs on its
/// own (the usual drum layout), top row first.
const DRUM_LAYOUT: [u8; PAD_COUNT] = [
    40, 41, 42, 43, 48, 49, 50, 51, 36, 37, 38, 39, 44, 45, 46, 47,
];
/// Notes the pads send on the controller's DAW port, top row first.
const DAW_LAYOUT: [u8; PAD_COUNT] = [
    96, 97, 98, 99, 100, 101, 102, 103, 112, 113, 114, 115, 116, 117, 118, 119,
];
const DRUM_CHANNEL: u8 = 9;
/// The engine plays notes from here up on the drum channel as rack channels.
const RACK_BASE_NOTE: u8 = 36;
/// The note of the bottom-left pad in instrument mode.
const INSTRUMENT_BASE_NOTE: u8 = 60;
/// The Shift button: a control change on MIDI channel 16.
const SHIFT_STATUS: u8 = 0xBF;
const SHIFT_CC: u8 = 108;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PadMode {
    /// Each pad plays one rack channel.
    #[default]
    Rack,
    /// The pads play notes on the selected channel.
    Instrument,
    /// The pads switch the selected channel's steps on and off.
    Sequencer,
}

impl PadMode {
    pub const ALL: [PadMode; 3] = [PadMode::Rack, PadMode::Instrument, PadMode::Sequencer];

    pub fn label(self) -> &'static str {
        match self {
            PadMode::Rack => "Channel rack",
            PadMode::Instrument => "Instrument",
            PadMode::Sequencer => "Sequencer",
        }
    }

    fn from_index(index: u8) -> PadMode {
        match index {
            1 => PadMode::Instrument,
            2 => PadMode::Sequencer,
            _ => PadMode::Rack,
        }
    }
}

/// Pad state shared between the MIDI thread, which reads it for every pad
/// hit, and the interface, which shows and sets the mode.
#[derive(Default)]
pub struct PadState {
    mode: AtomicU8,
    shift: AtomicBool,
}

impl PadState {
    pub fn mode(&self) -> PadMode {
        PadMode::from_index(self.mode.load(Ordering::Relaxed))
    }

    pub fn set_mode(&self, mode: PadMode) {
        self.mode.store(mode as u8, Ordering::Relaxed);
    }

    pub fn shift(&self) -> bool {
        self.shift.load(Ordering::Relaxed)
    }

    pub fn set_shift(&self, held: bool) {
        self.shift.store(held, Ordering::Relaxed);
    }
}

/// Whether a message is the Shift button, and if so whether it is held.
pub fn shift_message(message: [u8; 3]) -> Option<bool> {
    (message[0] == SHIFT_STATUS && message[1] == SHIFT_CC).then_some(message[2] > 0)
}

/// The pad a note message comes from, and its velocity (0 for a release).
/// `daw` says whether the message arrived on the controller's DAW port.
pub fn pad_hit(daw: bool, message: [u8; 3]) -> Option<(usize, u8)> {
    let [status, note, velocity] = message;
    let velocity = match status & 0xF0 {
        0x90 => velocity,
        0x80 => 0,
        _ => return None,
    };
    let layout = if daw {
        &DAW_LAYOUT
    } else if status & 0x0F == DRUM_CHANNEL {
        &DRUM_LAYOUT
    } else {
        return None;
    };
    let pad = layout.iter().position(|&n| n == note)?;
    Some((pad, velocity))
}

/// What a pad hit does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PadAction {
    /// Play this message through the engine.
    Play([u8; 3]),
    SwitchMode(PadMode),
    /// Toggle a step of the selected channel.
    Step(usize),
    Nothing,
}

pub fn pad_action(mode: PadMode, shift: bool, pad: usize, velocity: u8) -> PadAction {
    let pressed = velocity > 0;
    if shift {
        return match PadMode::ALL.get(pad) {
            Some(&mode) if pressed => PadAction::SwitchMode(mode),
            _ => PadAction::Nothing,
        };
    }
    let status = if pressed { 0x90 } else { 0x80 };
    match mode {
        PadMode::Rack => {
            PadAction::Play([status | DRUM_CHANNEL, RACK_BASE_NOTE + pad as u8, velocity])
        }
        PadMode::Instrument => {
            // The bottom row is the lower octave, like a keyboard under a keyboard.
            let step = (pad + PAD_COUNT / 2) % PAD_COUNT;
            PadAction::Play([status, INSTRUMENT_BASE_NOTE + step as u8, velocity])
        }
        PadMode::Sequencer if pressed => PadAction::Step(pad),
        PadMode::Sequencer => PadAction::Nothing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pads_are_numbered_top_row_first_in_both_layouts() {
        assert_eq!(pad_hit(false, [0x99, 40, 100]), Some((0, 100)));
        assert_eq!(pad_hit(false, [0x99, 36, 90]), Some((8, 90)));
        assert_eq!(pad_hit(false, [0x89, 47, 64]), Some((15, 0)));
        assert_eq!(pad_hit(true, [0x90, 96, 100]), Some((0, 100)));
        assert_eq!(pad_hit(true, [0x90, 119, 0]), Some((15, 0)));
    }

    #[test]
    fn keyboard_keys_and_controls_are_not_pads() {
        assert_eq!(pad_hit(false, [0x90, 40, 100]), None);
        assert_eq!(pad_hit(false, [0x99, 60, 100]), None);
        assert_eq!(pad_hit(false, [0xB9, 40, 100]), None);
        assert_eq!(pad_hit(true, [0x90, 60, 100]), None);
    }

    #[test]
    fn shift_with_the_first_three_pads_picks_the_mode() {
        for (pad, mode) in PadMode::ALL.into_iter().enumerate() {
            assert_eq!(
                pad_action(PadMode::Rack, true, pad, 100),
                PadAction::SwitchMode(mode)
            );
        }
        assert_eq!(pad_action(PadMode::Rack, true, 3, 100), PadAction::Nothing);
        assert_eq!(pad_action(PadMode::Rack, true, 0, 0), PadAction::Nothing);
    }

    #[test]
    fn rack_mode_plays_one_channel_per_pad() {
        assert_eq!(
            pad_action(PadMode::Rack, false, 2, 100),
            PadAction::Play([0x99, 38, 100])
        );
        assert_eq!(
            pad_action(PadMode::Rack, false, 2, 0),
            PadAction::Play([0x89, 38, 0])
        );
    }

    #[test]
    fn instrument_mode_plays_notes_rising_from_the_bottom_left_pad() {
        assert_eq!(
            pad_action(PadMode::Instrument, false, 8, 80),
            PadAction::Play([0x90, 60, 80])
        );
        assert_eq!(
            pad_action(PadMode::Instrument, false, 0, 80),
            PadAction::Play([0x90, 68, 80])
        );
    }

    #[test]
    fn sequencer_mode_toggles_a_step_on_press_only() {
        assert_eq!(
            pad_action(PadMode::Sequencer, false, 5, 1),
            PadAction::Step(5)
        );
        assert_eq!(
            pad_action(PadMode::Sequencer, false, 5, 0),
            PadAction::Nothing
        );
    }

    #[test]
    fn shift_is_a_control_change_on_channel_sixteen() {
        assert_eq!(shift_message([0xBF, 108, 127]), Some(true));
        assert_eq!(shift_message([0xBF, 108, 0]), Some(false));
        assert_eq!(shift_message([0xB0, 108, 127]), None);
    }

    #[test]
    fn pad_state_remembers_mode_and_shift() {
        let state = PadState::default();
        assert_eq!(state.mode(), PadMode::Rack);
        state.set_mode(PadMode::Sequencer);
        state.set_shift(true);
        assert_eq!(state.mode(), PadMode::Sequencer);
        assert!(state.shift());
    }
}
