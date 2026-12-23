//! MIDI learn: binding a controller's knobs and buttons (control changes) to
//! things in Fader.

use serde::{Deserialize, Serialize};

/// A control on a MIDI controller: a control-change number on a MIDI channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub channel: u8,
    pub cc: u8,
}

/// Something in Fader a control can drive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Target {
    TogglePlay,
    ToggleRecord,
    /// Records the voice as a new pattern.
    RecordVoice,
    ToggleVocoder,
    PrevChannel,
    NextChannel,
    Tempo,
    MasterVolume,
    SelectedVolume,
    SelectedPan,
    SelectedCutoff,
    SelectedResonance,
    /// Volume of a mixer insert (1-based).
    MixerVolume(usize),
}

impl Target {
    /// Buttons act once when pressed; the rest follow the control's value.
    pub fn is_button(self) -> bool {
        matches!(
            self,
            Target::TogglePlay
                | Target::ToggleRecord
                | Target::RecordVoice
                | Target::ToggleVocoder
                | Target::PrevChannel
                | Target::NextChannel
        )
    }

    pub fn label(self) -> String {
        match self {
            Target::TogglePlay => "Play / stop".to_string(),
            Target::ToggleRecord => "Record".to_string(),
            Target::RecordVoice => "Record voice".to_string(),
            Target::ToggleVocoder => "Vocoder on / off".to_string(),
            Target::PrevChannel => "Previous channel".to_string(),
            Target::NextChannel => "Next channel".to_string(),
            Target::Tempo => "Tempo".to_string(),
            Target::MasterVolume => "Master volume".to_string(),
            Target::SelectedVolume => "Selected channel volume".to_string(),
            Target::SelectedPan => "Selected channel pan".to_string(),
            Target::SelectedCutoff => "Selected synth cutoff".to_string(),
            Target::SelectedResonance => "Selected synth resonance".to_string(),
            Target::MixerVolume(track) => format!("Insert {track} volume"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Binding {
    pub source: Source,
    pub target: Target,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MidiMap {
    pub bindings: Vec<Binding>,
}

impl MidiMap {
    /// The control and value of a control-change message, if it is one.
    pub fn control_change(message: [u8; 3]) -> Option<(Source, u8)> {
        (message[0] & 0xF0 == 0xB0).then(|| {
            (
                Source {
                    channel: message[0] & 0x0F,
                    cc: message[1] & 0x7F,
                },
                message[2] & 0x7F,
            )
        })
    }

    /// Binds a control to a target. A control drives one target and a target
    /// has one control, so earlier bindings of either are replaced.
    pub fn bind(&mut self, source: Source, target: Target) {
        self.bindings
            .retain(|b| b.source != source && b.target != target);
        self.bindings.push(Binding { source, target });
    }

    pub fn unbind(&mut self, target: Target) {
        self.bindings.retain(|b| b.target != target);
    }

    pub fn source_of(&self, target: Target) -> Option<Source> {
        self.bindings
            .iter()
            .find(|b| b.target == target)
            .map(|b| b.source)
    }

    /// What a message drives, and its value (0..=127).
    pub fn lookup(&self, message: [u8; 3]) -> Option<(Target, u8)> {
        let (source, value) = Self::control_change(message)?;
        self.bindings
            .iter()
            .find(|b| b.source == source)
            .map(|b| (b.target, value))
    }
}

/// What a control does when nothing has been learned for it, following the
/// layout Novation's keyboards use: knobs 1 to 8 are control changes 21 to
/// 28 and set the volume of mixer inserts 1 to 8; the play, record and
/// up/down buttons send their own control changes. Launchkeys send the
/// buttons on MIDI channel 16; an FLkey Mini sends them on channel 1.
pub fn controller_default(message: [u8; 3]) -> Option<(Target, u8)> {
    const KNOBS: std::ops::RangeInclusive<u8> = 21..=28;
    const BUTTON_CHANNELS: [u8; 2] = [0, 15];
    let (source, value) = MidiMap::control_change(message)?;
    let button = BUTTON_CHANNELS.contains(&source.channel);
    let target = match source.cc {
        cc if KNOBS.contains(&cc) => Target::MixerVolume(usize::from(cc - KNOBS.start() + 1)),
        104 if button => Target::PrevChannel,
        105 if button => Target::NextChannel,
        115 if button => Target::TogglePlay,
        117 if button => Target::ToggleRecord,
        _ => return None,
    };
    Some((target, value))
}

/// MIDI realtime transport messages, which controllers send from their
/// play and stop buttons when no DAW integration is active.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Realtime {
    Start,
    Stop,
}

pub fn realtime(message: [u8; 3]) -> Option<Realtime> {
    match message[0] {
        0xFA | 0xFB => Some(Realtime::Start),
        0xFC => Some(Realtime::Stop),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KNOB: Source = Source { channel: 0, cc: 21 };

    #[test]
    fn control_change_is_parsed_and_notes_are_not() {
        assert_eq!(
            MidiMap::control_change([0xB2, 21, 64]),
            Some((Source { channel: 2, cc: 21 }, 64))
        );
        assert_eq!(MidiMap::control_change([0x90, 60, 100]), None);
    }

    #[test]
    fn bound_control_is_looked_up_with_its_value() {
        let mut map = MidiMap::default();
        map.bind(KNOB, Target::MasterVolume);
        assert_eq!(map.lookup([0xB0, 21, 99]), Some((Target::MasterVolume, 99)));
        assert_eq!(map.lookup([0xB0, 22, 99]), None);
        assert_eq!(map.lookup([0xB1, 21, 99]), None);
    }

    #[test]
    fn rebinding_replaces_both_the_old_control_and_the_old_target() {
        let mut map = MidiMap::default();
        map.bind(KNOB, Target::MasterVolume);
        map.bind(KNOB, Target::Tempo);
        assert_eq!(map.bindings.len(), 1);
        assert_eq!(map.source_of(Target::Tempo), Some(KNOB));
        map.bind(Source { channel: 0, cc: 22 }, Target::Tempo);
        assert_eq!(map.bindings.len(), 1);
        assert_eq!(map.lookup([0xB0, 21, 1]), None);
    }

    #[test]
    fn unbind_removes_the_binding() {
        let mut map = MidiMap::default();
        map.bind(KNOB, Target::MixerVolume(3));
        map.unbind(Target::MixerVolume(3));
        assert!(map.bindings.is_empty());
    }

    #[test]
    fn knobs_default_to_the_first_eight_mixer_inserts() {
        assert_eq!(
            controller_default([0xB0, 21, 64]),
            Some((Target::MixerVolume(1), 64))
        );
        assert_eq!(
            controller_default([0xBF, 28, 127]),
            Some((Target::MixerVolume(8), 127))
        );
        assert_eq!(controller_default([0xB0, 29, 64]), None);
        assert_eq!(controller_default([0x90, 21, 64]), None);
    }

    #[test]
    fn transport_and_channel_buttons_default_on_channel_sixteen_only() {
        assert_eq!(
            controller_default([0xBF, 115, 127]),
            Some((Target::TogglePlay, 127))
        );
        assert_eq!(
            controller_default([0xBF, 104, 127]),
            Some((Target::PrevChannel, 127))
        );
        assert_eq!(controller_default([0xB3, 115, 127]), None);
    }

    #[test]
    fn flkey_mini_channel_rack_buttons_arrive_on_channel_one() {
        // Captured from an FLkey Mini's DAW port: ▲ is CC 104, ▼ is CC 105.
        assert_eq!(
            controller_default([0xB0, 104, 127]),
            Some((Target::PrevChannel, 127))
        );
        assert_eq!(
            controller_default([0xB0, 105, 127]),
            Some((Target::NextChannel, 127))
        );
    }

    #[test]
    fn realtime_start_continue_and_stop() {
        assert_eq!(realtime([0xFA, 0, 0]), Some(Realtime::Start));
        assert_eq!(realtime([0xFB, 0, 0]), Some(Realtime::Start));
        assert_eq!(realtime([0xFC, 0, 0]), Some(Realtime::Stop));
        assert_eq!(realtime([0x90, 60, 100]), None);
    }

    #[test]
    fn map_survives_a_json_round_trip() {
        let mut map = MidiMap::default();
        map.bind(KNOB, Target::MixerVolume(2));
        map.bind(
            Source {
                channel: 15,
                cc: 115,
            },
            Target::TogglePlay,
        );
        let json = serde_json::to_string(&map).unwrap();
        assert_eq!(serde_json::from_str::<MidiMap>(&json).unwrap(), map);
    }
}
