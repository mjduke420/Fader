//! A BOSS Katana MkII amp over USB: its panel as Fader sees it, and the
//! messages that read and change it.
//!
//! The amp's memory is a set of numbered addresses, read and written with
//! Roland's system exclusive messages. What it plays right now is the
//! "temporary" patch; the nine stored ones (the panel and two banks of four
//! channels) only change when they are saved. Each knob on the panel has an
//! address of its own, and writing there does what turning it does.
//!
//! The addresses follow the map of BOSS Tone Studio as published by the Haze
//! and Kaze-Katana projects, and were checked against a Katana-100 MkII.

mod link;
mod session;

pub use link::KatanaLink;
pub use session::{Patch, BLOCKS};

/// The panel, then channels 1 to 4 of bank A and of bank B.
pub const SLOTS: usize = 9;
pub const SLOT_LABELS: [&str; SLOTS] = ["PANEL", "A1", "A2", "A3", "A4", "B1", "B2", "B3", "B4"];
/// Letters in a preset's name.
pub const NAME_LEN: usize = 16;
pub const KNOB_MAX: u8 = 100;
/// The amp types from the bottom of the knob's travel to the top.
pub const AMP_TYPES: [&str; 5] = ["ACOUSTIC", "CLEAN", "CRUNCH", "LEAD", "BROWN"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Effect {
    Booster,
    Mod,
    Fx,
    Delay,
    Reverb,
}

impl Effect {
    pub const ALL: [Effect; 5] = [
        Effect::Booster,
        Effect::Mod,
        Effect::Fx,
        Effect::Delay,
        Effect::Reverb,
    ];

    pub fn label(self) -> &'static str {
        ["BOOSTER", "MOD", "FX", "DELAY", "REVERB"][self as usize]
    }

    /// What one of the amp's numbered effects is called.
    pub fn kind_name(self, kind: u8) -> &'static str {
        let names: &[(u8, &str)] = match self {
            Effect::Booster => &BOOSTERS,
            Effect::Mod | Effect::Fx => &MODS,
            Effect::Delay => &DELAYS,
            Effect::Reverb => &REVERBS,
        };
        names
            .iter()
            .find(|(number, _)| *number == kind)
            .map_or("Other", |(_, name)| name)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Knob {
    Gain,
    Volume,
    Bass,
    Middle,
    Treble,
    Presence,
    Effect(Effect),
}

impl Knob {
    /// Its place in the status block.
    fn place(self) -> usize {
        match self {
            Knob::Gain => 1,
            Knob::Volume => 2,
            Knob::Bass => 3,
            Knob::Middle => 4,
            Knob::Treble => 5,
            Knob::Presence => 6,
            Knob::Effect(effect) => 7 + effect as usize,
        }
    }
}

/// An effect's button: which of its three effects is on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Light {
    #[default]
    Off,
    Green,
    Red,
    Yellow,
}

impl Light {
    pub const COLOURS: [Light; 3] = [Light::Green, Light::Red, Light::Yellow];

    fn from_byte(byte: u8) -> Self {
        match byte {
            1 => Light::Green,
            2 => Light::Red,
            3 => Light::Yellow,
            _ => Light::Off,
        }
    }
}

/// Something to do on the amp.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AmpCommand {
    /// 0 to `KNOB_MAX`; an effect's knob at 0 is off.
    Turn(Knob, u8),
    AmpType(u8),
    Variation,
    /// Presses an effect's button: the next colour, or on if it is off.
    Press(Effect),
    /// Picks one of an effect's three, or switches it off.
    Pick(Effect, Light),
    /// The tap button; the second sets the delay time.
    Tap,
    /// Recalls a stored preset, or the panel (0).
    Recall(u8),
    /// Renames the sound being played; it is stored when saved.
    Rename(String),
    /// Stores the sound being played on a channel, 1 to 8.
    Save(u8),
    /// Puts back what the last save replaced.
    UndoSave,
}

/// Something that happened on the amp.
#[derive(Clone, Debug, PartialEq)]
pub enum AmpEvent {
    /// The panel as it is now, whoever changed it.
    Panel(Box<Panel>),
    /// There is no amp to talk to, and why.
    Gone(String),
    Saved(u8),
    SaveUndone(u8),
    Problem(String),
}

/// The amp's panel.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Panel {
    /// The channel being played; 0 is the panel.
    pub slot: u8,
    /// The stored presets' names.
    pub names: [String; SLOTS],
    /// The name of the sound being played.
    pub name: String,
    pub amp_type: u8,
    pub variation: bool,
    knobs: [u8; 12],
    lights: [Light; 5],
    kinds: [[u8; 3]; 5],
    pub delay_ms: u16,
    /// The sound differs from the stored preset.
    pub edited: bool,
    /// The channel whose last save can be undone.
    pub undo: Option<u8>,
}

impl Panel {
    /// A knob's position. `None` for an effect that is on without one, as
    /// when it was set from BOSS's own editor.
    pub fn knob(&self, knob: Knob) -> Option<u8> {
        let raw = self.knobs[knob.place()];
        match knob {
            Knob::Effect(effect) if raw == 0 => (self.light(effect) == Light::Off).then_some(0),
            Knob::Effect(_) => Some(raw - 1),
            _ => Some(raw),
        }
    }

    pub fn light(&self, effect: Effect) -> Light {
        self.lights[effect as usize]
    }

    /// The effect behind one of a button's colours.
    pub fn kind(&self, effect: Effect, light: Light) -> &'static str {
        match light {
            Light::Off => "Off",
            colour => effect.kind_name(self.kinds[effect as usize][colour as usize - 1]),
        }
    }
}

/// An address written as the four hexadecimal bytes the amp's map uses, as
/// one number that can be counted up. Each byte carries seven bits.
const fn at(address: u32) -> u32 {
    (address >> 24 & 0x7f) << 21
        | (address >> 16 & 0x7f) << 14
        | (address >> 8 & 0x7f) << 7
        | address & 0x7f
}

const fn bytes_of(number: u32) -> [u8; 4] {
    [
        (number >> 21 & 0x7f) as u8,
        (number >> 14 & 0x7f) as u8,
        (number >> 7 & 0x7f) as u8,
        (number & 0x7f) as u8,
    ]
}

/// Every message starts with this: Roland, any unit, the Katana.
const HEAD: [u8; 7] = [0xF0, 0x41, 0x00, 0x00, 0x00, 0x00, 0x33];
const READ: u8 = 0x11;
const WRITE: u8 = 0x12;
const END: u8 = 0xF7;
const WHO_ARE_YOU: [u8; 6] = [0xF0, 0x7E, 0x7F, 0x06, 0x01, END];

fn message(kind: u8, address: u32, data: &[u8]) -> Vec<u8> {
    let mut message = HEAD.to_vec();
    message.push(kind);
    message.extend(bytes_of(address));
    message.extend(data);
    let sum = checksum(&message[HEAD.len() + 1..]);
    message.extend([sum, END]);
    message
}

fn checksum(body: &[u8]) -> u8 {
    let sum: u32 = body.iter().map(|&b| u32::from(b)).sum();
    ((128 - sum % 128) % 128) as u8
}

/// The address and data in a message from the amp, if it is whole.
fn parse(message: &[u8]) -> Option<(u32, &[u8])> {
    let body = message.strip_prefix(&HEAD)?.strip_prefix(&[WRITE])?;
    let (body, end) = body.split_at_checked(body.len().checked_sub(2)?)?;
    if end != [checksum(body), END] || body.iter().any(|b| *b > 0x7f) {
        return None;
    }
    let (address, data) = body.split_first_chunk::<4>()?;
    Some((at(u32::from_be_bytes(*address)), data))
}

/// Whether an answer to `WHO_ARE_YOU` is a Katana MkII's; the first Katana
/// has another map and must not be written to. `None` if it is no answer.
fn is_mk2(message: &[u8]) -> Option<bool> {
    const FIRST_MK2_VERSION: u8 = 5;
    let answer = message.strip_prefix(&[0xF0, 0x7E])?;
    match answer {
        [_, 0x06, 0x02, 0x41, 0x33, 0x03, _, _, version, ..] => Some(*version >= FIRST_MK2_VERSION),
        [_, 0x06, 0x02, ..] => Some(false),
        _ => None,
    }
}

const BOOSTERS: [(u8, &str); 23] = [
    (0, "Mid boost"),
    (1, "Clean boost"),
    (2, "Treble boost"),
    (3, "Crunch OD"),
    (4, "Natural OD"),
    (5, "Warm OD"),
    (6, "Fat DS"),
    (8, "Metal DS"),
    (9, "Oct fuzz"),
    (10, "Blues drive"),
    (11, "Overdrive"),
    (12, "T-Scream"),
    (13, "Turbo OD"),
    (14, "Distortion"),
    (15, "Rat"),
    (16, "Guv DS"),
    (17, "DST+"),
    (18, "Metal zone"),
    (19, "'60s fuzz"),
    (20, "Muff fuzz"),
    (21, "HM-2"),
    (22, "Metal core"),
    (23, "Centa OD"),
];
const MODS: [(u8, &str); 31] = [
    (0, "T.wah"),
    (1, "Auto wah"),
    (2, "Pedal wah"),
    (3, "Comp"),
    (4, "Limiter"),
    (6, "Graphic EQ"),
    (7, "Param EQ"),
    (9, "Guitar sim"),
    (10, "Slow gear"),
    (12, "Wave synth"),
    (14, "Octave"),
    (15, "Pitch shift"),
    (16, "Harmonist"),
    (18, "Ac. process"),
    (19, "Phaser"),
    (20, "Flanger"),
    (21, "Tremolo"),
    (22, "Rotary"),
    (23, "Uni-V"),
    (25, "Slicer"),
    (26, "Vibrato"),
    (27, "Ring mod"),
    (28, "Humanizer"),
    (29, "Chorus"),
    (31, "Ac. guitar"),
    (35, "Phaser 90E"),
    (36, "Flanger 117E"),
    (37, "Wah 95E"),
    (38, "DC-30"),
    (39, "Heavy octave"),
    (40, "Pedal bend"),
];
const DELAYS: [(u8, &str); 8] = [
    (0, "Digital"),
    (1, "Pan"),
    (2, "Stereo"),
    (6, "Reverse"),
    (7, "Analog"),
    (8, "Tape echo"),
    (9, "Modulate"),
    (10, "SDE-3000"),
];
const REVERBS: [(u8, &str); 5] = [
    (1, "Room"),
    (3, "Hall"),
    (4, "Plate"),
    (5, "Spring"),
    (6, "Modulate"),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(text: &str) -> Vec<u8> {
        text.split(' ')
            .map(|b| u8::from_str_radix(b, 16).unwrap())
            .collect()
    }

    #[test]
    fn messages_match_those_a_real_amp_answered() {
        let ask = message(READ, at(0x6000_0000), &bytes_of(16));
        assert_eq!(
            ask,
            bytes("F0 41 00 00 00 00 33 11 60 00 00 00 00 00 00 10 10 F7")
        );
        let answer = bytes("F0 41 00 00 00 00 33 12 10 08 00 00 62 72 6F 77 6E 20 20 20 20 20 20 20 20 20 20 20 60 F7");
        let (address, data) = parse(&answer).unwrap();
        assert_eq!((address, data), (at(0x1008_0000), &b"brown           "[..]));
        assert_eq!(message(WRITE, address, data), answer);
    }

    #[test]
    fn damaged_and_foreign_messages_are_ignored() {
        let good = message(WRITE, at(0x6000_0651), &[40]);
        assert!(parse(&good).is_some());
        for cut in 0..good.len() {
            assert_eq!(parse(&good[..cut]), None, "cut to {cut}");
        }
        let mut wrong = good.clone();
        wrong[12] ^= 1;
        assert_eq!(parse(&wrong), None);
        assert_eq!(parse(&message(READ, at(0x6000_0651), &[40])), None);
    }

    #[test]
    fn addresses_count_over_the_seven_bit_edge() {
        assert_eq!(bytes_of(at(0x6000_017F) + 1), [0x60, 0, 2, 0]);
        assert_eq!(at(0x6000_0650) - at(0x6000_0000), 848);
    }

    #[test]
    fn only_a_mk2_is_accepted() {
        let mk2 = bytes("F0 7E 00 06 02 41 33 03 00 00 06 00 00 00 F7");
        assert_eq!(is_mk2(&mk2), Some(true));
        let first = bytes("F0 7E 00 06 02 41 33 03 00 00 03 01 00 00 F7");
        assert_eq!(is_mk2(&first), Some(false));
        let gen3 = bytes("F0 7E 10 06 02 41 07 05 00 00 00 00 00 00 F7");
        assert_eq!(is_mk2(&gen3), Some(false));
        assert_eq!(is_mk2(&message(WRITE, 0, &[1])), None);
    }

    #[test]
    fn an_effect_that_is_on_without_a_knob_position_says_so() {
        let mut panel = Panel::default();
        let knob = Knob::Effect(Effect::Mod);
        assert_eq!(panel.knob(knob), Some(0), "off");
        panel.lights[Effect::Mod as usize] = Light::Green;
        assert_eq!(panel.knob(knob), None);
        panel.knobs[knob.place()] = 32;
        assert_eq!(panel.knob(knob), Some(31));
    }
}
