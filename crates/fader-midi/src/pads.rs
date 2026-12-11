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
/// On the controller's DAW port each pad layout has its own notes: the top
/// row counts up from a base note and the bottom row sits 16 above it.
const DAW_ROW_STEP: u8 = 0x10;
const PADS_PER_ROW: u8 = 8;
/// The control change, on MIDI channel 16, with which the controller says
/// which pad layout it is in, and with which it can be told to change.
const LAYOUT_STATUS: u8 = 0xBF;
const LAYOUT_CC: u8 = 3;
const DRUM_CHANNEL: u8 = 9;
/// In its custom pad layout an FLkey Mini sends pad N as note N - 1 on MIDI
/// channel 7 (seen on the MIDI port, not the DAW port).
const CUSTOM_CHANNEL: u8 = 6;
/// The engine plays notes from here up on the drum channel as rack channels.
const RACK_BASE_NOTE: u8 = 36;
/// The note of the bottom-left pad in instrument mode.
const INSTRUMENT_BASE_NOTE: u8 = 60;
/// The Shift button: control change 108 (seen on MIDI channel 1 on an FLkey Mini).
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

    /// The number the controller uses for this mode's pad layout.
    fn layout(self) -> u8 {
        match self {
            PadMode::Rack => 2,
            PadMode::Instrument => 9,
            PadMode::Sequencer => 11,
        }
    }

    /// The note of the top-left pad on the DAW port in this mode's layout.
    fn daw_base(self) -> u8 {
        match self {
            PadMode::Rack => 0x60,
            PadMode::Instrument => 0x40,
            PadMode::Sequencer => 0x20,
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
    /// Live mode: the top row launches deck A's pads, the bottom row deck B's.
    live: AtomicBool,
}

impl PadState {
    pub fn live(&self) -> bool {
        self.live.load(Ordering::Relaxed)
    }

    pub fn set_live(&self, on: bool) {
        self.live.store(on, Ordering::Relaxed);
    }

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

/// A colour a channel can have: its number in the palette Novation's pad
/// lights use, and how it looks on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PadColour {
    pub led: u8,
    pub rgb: [u8; 3],
}

/// The colours rack channels take in turn.
/// How many colours a channel can pick from.
pub const CHANNEL_COLOUR_COUNT: usize = 8;
const CHANNEL_COLOURS: [PadColour; CHANNEL_COLOUR_COUNT] = [
    PadColour {
        led: 5,
        rgb: [240, 70, 70],
    },
    PadColour {
        led: 9,
        rgb: [250, 150, 50],
    },
    PadColour {
        led: 13,
        rgb: [240, 215, 60],
    },
    PadColour {
        led: 21,
        rgb: [80, 215, 90],
    },
    PadColour {
        led: 33,
        rgb: [70, 215, 205],
    },
    PadColour {
        led: 45,
        rgb: [85, 125, 250],
    },
    PadColour {
        led: 49,
        rgb: [160, 105, 250],
    },
    PadColour {
        led: 57,
        rgb: [250, 105, 180],
    },
];
const LED_OFF: u8 = 0;
const LED_DIM_WHITE: u8 = 1;
const LED_WHITE: u8 = 3;
/// Instrument mode lights every pad blue.
const LED_INSTRUMENT: u8 = 45;
/// In the pad palette each colour's dim shade is two places after it.
const DIM_OFFSET: u8 = 2;

/// The colour at a place in the palette; places past the end wrap round.
pub fn channel_colour(place: usize) -> PadColour {
    CHANNEL_COLOURS[place % CHANNEL_COLOURS.len()]
}

/// What the pad lights depend on.
pub struct PadView {
    pub mode: PadMode,
    /// The palette place of the rack channel each pad plays, if there is one.
    pub colours: [Option<usize>; PAD_COUNT],
    /// The palette place of the selected channel.
    pub selected_colour: usize,
    /// Which of the selected channel's first sixteen steps are on.
    pub steps: [bool; PAD_COUNT],
    /// The step under the playhead, while the pattern plays.
    pub playhead: Option<usize>,
    pub held: [bool; PAD_COUNT],
}

/// The palette colour each pad should show. A held pad is white. Otherwise
/// rack mode shows each channel's colour, instrument mode is blue, and
/// sequencer mode shows the selected channel's steps in its colour.
pub fn pad_lights(view: &PadView) -> [u8; PAD_COUNT] {
    std::array::from_fn(|pad| {
        if view.held[pad] {
            return LED_WHITE;
        }
        match view.mode {
            PadMode::Rack => {
                view.colours[pad].map_or(LED_OFF, |place| channel_colour(place).led + DIM_OFFSET)
            }
            PadMode::Instrument => LED_INSTRUMENT + DIM_OFFSET,
            PadMode::Sequencer if view.playhead == Some(pad) => LED_WHITE,
            PadMode::Sequencer if view.steps[pad] => channel_colour(view.selected_colour).led,
            PadMode::Sequencer => LED_DIM_WHITE,
        }
    })
}

/// What a pad shows in live mode. The number is the palette place of the
/// pattern's colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LivePad {
    Empty,
    Assigned(usize),
    /// Assigned to play once; pulses slowly to tell it from a loop.
    AssignedOnce(usize),
    /// Waiting for the next launch line; blinks.
    Queued(usize),
    Playing(usize),
}

/// The palette colour of each pad in live mode: a held pad is white, an
/// assigned pad dim, the playing pad bright, a queued pad blinks with
/// `blink_on` and a one-shot pad pulses with the slower `pulse_on`.
pub fn live_pad_lights(
    pads: &[LivePad; PAD_COUNT],
    held: &[bool; PAD_COUNT],
    blink_on: bool,
    pulse_on: bool,
) -> [u8; PAD_COUNT] {
    std::array::from_fn(|pad| {
        if held[pad] {
            return LED_WHITE;
        }
        match pads[pad] {
            LivePad::Empty => LED_OFF,
            LivePad::Assigned(place) => channel_colour(place).led + DIM_OFFSET,
            LivePad::AssignedOnce(place) if pulse_on => channel_colour(place).led + DIM_OFFSET,
            LivePad::AssignedOnce(_) => LED_OFF,
            LivePad::Playing(place) => channel_colour(place).led,
            LivePad::Queued(place) if blink_on => channel_colour(place).led,
            LivePad::Queued(_) => LED_OFF,
        }
    })
}

/// The message that sets one pad's light, for the controller's DAW port.
/// Lights are addressed by the pad's note in the layout the controller is in.
pub fn light_message(mode: PadMode, pad: usize, colour: u8) -> [u8; 3] {
    let pad = (pad % PAD_COUNT) as u8;
    let note = mode.daw_base() + pad % PADS_PER_ROW + DAW_ROW_STEP * (pad / PADS_PER_ROW);
    [0x90, note, colour & 0x7F]
}

/// The message that puts the controller's pads in a mode's layout.
pub fn layout_message(mode: PadMode) -> [u8; 3] {
    [LAYOUT_STATUS, LAYOUT_CC, mode.layout()]
}

/// The pad mode the controller says it switched to (Shift and a pad, on the
/// controller itself). `None` for other messages and for layouts Fader has
/// no mode for.
pub fn layout_report(message: [u8; 3]) -> Option<PadMode> {
    if message[0] != LAYOUT_STATUS || message[1] != LAYOUT_CC {
        return None;
    }
    PadMode::ALL
        .into_iter()
        .find(|mode| mode.layout() == message[2])
}

/// Whether a message is the Shift button, and if so whether it is held.
pub fn shift_message(message: [u8; 3]) -> Option<bool> {
    (message[0] & 0xF0 == 0xB0 && message[1] == SHIFT_CC).then_some(message[2] > 0)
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
    if daw {
        // Any of the three layouts: rows start at 0x20, 0x40 or 0x60.
        let (row, column) = (note / DAW_ROW_STEP, note % DAW_ROW_STEP);
        let known = (2..=7).contains(&row) && column < PADS_PER_ROW;
        return known.then(|| ((column + PADS_PER_ROW * (row % 2)) as usize, velocity));
    }
    match status & 0x0F {
        // The controller's own (custom) pad layout: pad N is note N - 1.
        CUSTOM_CHANNEL if (note as usize) < PAD_COUNT => Some((note as usize, velocity)),
        DRUM_CHANNEL => {
            let pad = DRUM_LAYOUT.iter().position(|&n| n == note)?;
            Some((pad, velocity))
        }
        _ => None,
    }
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
    fn live_pads_show_empty_assigned_playing_and_blinking_queued() {
        let mut pads = [LivePad::Empty; PAD_COUNT];
        pads[0] = LivePad::Assigned(2);
        pads[1] = LivePad::Playing(2);
        pads[2] = LivePad::Queued(2);
        let held = [false; PAD_COUNT];
        pads[4] = LivePad::AssignedOnce(2);
        let on = live_pad_lights(&pads, &held, true, true);
        let off = live_pad_lights(&pads, &held, false, false);
        let colour = channel_colour(2).led;
        assert_eq!(on[0], colour + DIM_OFFSET);
        assert_eq!(on[1], colour);
        assert_eq!((on[2], off[2]), (colour, LED_OFF), "queued blinks");
        assert_eq!(on[3], LED_OFF);
        assert_eq!(
            (on[4], off[4]),
            (colour + DIM_OFFSET, LED_OFF),
            "one-shots pulse"
        );
        let mut held = held;
        held[3] = true;
        assert_eq!(live_pad_lights(&pads, &held, true, true)[3], LED_WHITE);
    }

    #[test]
    fn live_mode_is_off_until_switched_on() {
        let state = PadState::default();
        assert!(!state.live());
        state.set_live(true);
        assert!(state.live());
    }

    #[test]
    fn pads_are_numbered_top_row_first_in_both_layouts() {
        assert_eq!(pad_hit(false, [0x99, 40, 100]), Some((0, 100)));
        assert_eq!(pad_hit(false, [0x99, 36, 90]), Some((8, 90)));
        assert_eq!(pad_hit(false, [0x89, 47, 64]), Some((15, 0)));
        assert_eq!(pad_hit(true, [0x90, 96, 100]), Some((0, 100)));
        assert_eq!(pad_hit(true, [0x90, 119, 0]), Some((15, 0)));
    }

    #[test]
    fn the_custom_layout_sends_pads_as_notes_0_to_15_on_channel_7() {
        // Captured from an FLkey Mini: pad 1 then pad 5.
        assert_eq!(pad_hit(false, [0x96, 0, 127]), Some((0, 127)));
        assert_eq!(pad_hit(false, [0x86, 4, 0]), Some((4, 0)));
        assert_eq!(pad_hit(false, [0x96, 15, 90]), Some((15, 90)));
        assert_eq!(pad_hit(false, [0x96, 16, 90]), None, "past the last pad");
        assert_eq!(pad_hit(false, [0x90, 4, 90]), None, "a key on channel 1");
    }

    #[test]
    fn keyboard_keys_and_controls_are_not_pads() {
        assert_eq!(pad_hit(false, [0x90, 40, 100]), None);
        assert_eq!(pad_hit(false, [0x99, 60, 100]), None);
        assert_eq!(pad_hit(false, [0xB9, 40, 100]), None);
        assert_eq!(pad_hit(true, [0x90, 60, 100]), None);
        assert_eq!(pad_hit(true, [0x90, 0x18, 100]), None);
    }

    #[test]
    fn pads_are_read_in_every_layout_of_the_daw_port() {
        assert_eq!(pad_hit(true, [0x90, 0x40, 100]), Some((0, 100)));
        assert_eq!(pad_hit(true, [0x90, 0x51, 100]), Some((9, 100)));
        assert_eq!(pad_hit(true, [0x90, 0x21, 100]), Some((1, 100)));
        assert_eq!(pad_hit(true, [0x90, 0x37, 0]), Some((15, 0)));
    }

    #[test]
    fn the_controller_reports_and_takes_its_pad_layout() {
        assert_eq!(layout_report([0xBF, 3, 2]), Some(PadMode::Rack));
        assert_eq!(layout_report([0xBF, 3, 9]), Some(PadMode::Instrument));
        assert_eq!(layout_report([0xBF, 3, 11]), Some(PadMode::Sequencer));
        assert_eq!(layout_report([0xBF, 3, 5]), None, "custom layout");
        assert_eq!(layout_report([0xBF, 21, 2]), None);
        for mode in PadMode::ALL {
            assert_eq!(layout_report(layout_message(mode)), Some(mode));
        }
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
        assert_eq!(shift_message([0xB0, 108, 127]), Some(true));
        assert_eq!(shift_message([0xB0, 107, 127]), None);
        assert_eq!(shift_message([0x90, 108, 127]), None);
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

    fn view(mode: PadMode) -> PadView {
        PadView {
            mode,
            colours: std::array::from_fn(|pad| (pad < 3).then_some(pad)),
            selected_colour: 1,
            steps: [false; PAD_COUNT],
            playhead: None,
            held: [false; PAD_COUNT],
        }
    }

    #[test]
    fn rack_mode_lights_one_pad_per_channel_in_its_colour() {
        let lights = pad_lights(&view(PadMode::Rack));
        assert_eq!(lights[0], channel_colour(0).led + DIM_OFFSET);
        assert_eq!(lights[2], channel_colour(2).led + DIM_OFFSET);
        assert_eq!(lights[3], LED_OFF);
        assert_ne!(lights[0], lights[1]);
    }

    #[test]
    fn a_held_pad_is_white_in_every_mode() {
        for mode in PadMode::ALL {
            let mut view = view(mode);
            view.held[9] = true;
            assert_eq!(pad_lights(&view)[9], LED_WHITE);
        }
    }

    #[test]
    fn each_mode_lights_the_pads_differently() {
        let rack = pad_lights(&view(PadMode::Rack));
        let instrument = pad_lights(&view(PadMode::Instrument));
        let sequencer = pad_lights(&view(PadMode::Sequencer));
        assert!(instrument.iter().all(|&l| l == LED_INSTRUMENT + DIM_OFFSET));
        assert_ne!(rack, instrument);
        assert_ne!(instrument, sequencer);
    }

    #[test]
    fn sequencer_mode_shows_steps_in_the_channel_colour_and_the_playhead() {
        let mut view = view(PadMode::Sequencer);
        view.steps[4] = true;
        view.playhead = Some(6);
        let lights = pad_lights(&view);
        assert_eq!(lights[4], channel_colour(1).led);
        assert_eq!(lights[6], LED_WHITE);
        assert_eq!(lights[0], LED_DIM_WHITE);
    }

    #[test]
    fn light_messages_address_pads_by_their_daw_port_note() {
        assert_eq!(light_message(PadMode::Rack, 0, 5), [0x90, 0x60, 5]);
        assert_eq!(light_message(PadMode::Rack, 15, 21), [0x90, 0x77, 21]);
        assert_eq!(light_message(PadMode::Instrument, 8, 3), [0x90, 0x50, 3]);
        assert_eq!(light_message(PadMode::Sequencer, 1, 3), [0x90, 0x21, 3]);
    }
}
