//! MIDI input: connects to every input port and forwards short messages.
//! Controllers are handled as standard class-compliant MIDI devices; an
//! FLkey's second ("DAW") port is also asked to report its buttons.

pub mod katana;
mod mapping;
mod pads;

pub use mapping::{controller_default, realtime, Binding, MidiMap, Realtime, Source, Target};
pub use pads::{
    channel_colour, layout_message, layout_report, light_message, live_pad_lights, pad_action,
    pad_hit, pad_lights, shift_message, LivePad, PadAction, PadColour, PadMode, PadState, PadView,
    CHANNEL_COLOUR_COUNT, PAD_COUNT,
};

use midir::{Ignore, MidiInput, MidiInputConnection, MidiOutput, MidiOutputConnection};

const CLIENT_NAME: &str = "Fader";
const MIDI_CLOCK: u8 = 0xF8;
/// ALSA's loopback port; listening to it would echo our own output.
const LOOPBACK_PORT: &str = "Midi Through";
/// Novation's request to switch a controller's DAW port on and off: a note
/// on MIDI channel 16, as in their published Launchkey programmer's guides.
const DAW_MODE_ON: [u8; 3] = [0x9F, 0x0C, 0x7F];
const DAW_MODE_OFF: [u8; 3] = [0x9F, 0x0C, 0x00];

/// True for a controller's second port, which carries its buttons and pads
/// rather than its keys. Windows names it "MIDIIN2 (...)", Linux "... DAW".
pub fn is_daw_port(name: &str) -> bool {
    let name = name.to_lowercase();
    name.contains("midiin2") || name.contains("midiout2") || name.contains("daw")
}

fn is_flkey(name: &str) -> bool {
    name.to_lowercase().contains("flkey")
}

/// An open connection to an FLkey's DAW port with DAW mode switched on, so
/// that Shift, the pads and the transport buttons are reported. Dropping it
/// switches DAW mode off again.
pub struct DawLink {
    connection: MidiOutputConnection,
    pub port: String,
}

impl DawLink {
    /// Finds the FLkey's DAW output and switches DAW mode on. `Ok(None)`
    /// when no FLkey is plugged in.
    pub fn open() -> Result<Option<DawLink>, String> {
        let output = MidiOutput::new(CLIENT_NAME).map_err(|e| e.to_string())?;
        let found = output.ports().into_iter().find_map(|port| {
            let name = output.port_name(&port).ok()?;
            (is_flkey(&name) && is_daw_port(&name)).then_some((port, name))
        });
        let Some((port, name)) = found else {
            return Ok(None);
        };
        let mut connection = output
            .connect(&port, "fader-out")
            .map_err(|e| format!("{name}: {e}"))?;
        connection
            .send(&DAW_MODE_ON)
            .map_err(|e| format!("{name}: {e}"))?;
        Ok(Some(DawLink {
            connection,
            port: name,
        }))
    }
}

impl DawLink {
    /// Sends a message to the controller, such as one that sets a pad light.
    pub fn send(&mut self, message: [u8; 3]) -> Result<(), String> {
        self.connection
            .send(&message)
            .map_err(|e| format!("{}: {e}", self.port))
    }
}

impl Drop for DawLink {
    fn drop(&mut self) {
        // Best effort: the controller also leaves DAW mode when unplugged.
        let _ = self.connection.send(&DAW_MODE_OFF);
    }
}

/// Open connections to the MIDI inputs. Dropping it closes them.
pub struct MidiHub {
    _connections: Vec<MidiInputConnection<()>>,
    /// Names of the ports that are connected.
    pub ports: Vec<String>,
    /// Ports that could not be opened, with the reason.
    pub errors: Vec<String>,
}

impl MidiHub {
    /// A hub with nothing connected.
    pub fn empty() -> Self {
        Self {
            _connections: Vec::new(),
            ports: Vec::new(),
            errors: Vec::new(),
        }
    }

    /// Connects to every MIDI input. `on_message` is called on the MIDI
    /// driver's thread with each channel or transport message, padded to
    /// three bytes, and whether it came from a controller's DAW port.
    pub fn connect_all<F>(on_message: F) -> Self
    where
        F: Fn(bool, [u8; 3]) + Send + Clone + 'static,
    {
        let mut hub = Self::empty();
        let probe = match MidiInput::new(CLIENT_NAME) {
            Ok(probe) => probe,
            Err(e) => {
                hub.errors.push(format!("MIDI is unavailable: {e}"));
                return hub;
            }
        };
        for port in probe.ports() {
            let name = probe
                .port_name(&port)
                .unwrap_or_else(|_| "Unknown MIDI port".to_string());
            if name.contains(LOOPBACK_PORT) {
                continue;
            }
            let callback = on_message.clone();
            let daw = is_daw_port(&name);
            let opened = MidiInput::new(CLIENT_NAME)
                .map_err(|e| e.to_string())
                .and_then(|mut input| {
                    input.ignore(Ignore::SysexAndActiveSense);
                    input
                        .connect(
                            &port,
                            "fader-in",
                            move |_, bytes, _| {
                                if let Some(message) = short_message(bytes) {
                                    callback(daw, message);
                                }
                            },
                            (),
                        )
                        .map_err(|e| e.to_string())
                });
            match opened {
                Ok(connection) => {
                    hub._connections.push(connection);
                    hub.ports.push(name);
                }
                Err(e) => hub.errors.push(format!("{name}: {e}")),
            }
        }
        hub
    }

    /// True when a Novation FLkey is among the connected ports.
    pub fn has_flkey(&self) -> bool {
        self.ports.iter().any(|p| is_flkey(p))
    }
}

/// Pads a channel or realtime message to three bytes; drops clock ticks,
/// SysEx and anything malformed.
fn short_message(bytes: &[u8]) -> Option<[u8; 3]> {
    let status = *bytes.first()?;
    if status < 0x80 || status == MIDI_CLOCK || status == 0xF0 || bytes.len() > 3 {
        return None;
    }
    let mut message = [0u8; 3];
    message[..bytes.len()].copy_from_slice(bytes);
    Some(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_message_pads_and_filters() {
        assert_eq!(short_message(&[0x90, 60, 100]), Some([0x90, 60, 100]));
        assert_eq!(short_message(&[0xFA]), Some([0xFA, 0, 0]));
        assert_eq!(short_message(&[0xC0, 5]), Some([0xC0, 5, 0]));
        assert_eq!(short_message(&[MIDI_CLOCK]), None);
        assert_eq!(short_message(&[0xF0, 1, 2, 3, 0xF7]), None);
        assert_eq!(short_message(&[]), None);
        assert_eq!(short_message(&[0x40, 1, 2]), None);
    }

    #[test]
    fn daw_ports_are_recognised_on_windows_and_linux() {
        assert!(is_daw_port("MIDIIN2 (FLkey Mini MIDI)"));
        assert!(is_daw_port("MIDIOUT2 (FLkey Mini MIDI)"));
        assert!(is_daw_port("FLkey Mini:FLkey Mini FLkey DAW 24:1"));
        assert!(!is_daw_port("FLkey Mini MIDI"));
    }

    #[test]
    fn flkey_is_recognised_by_port_name() {
        let mut hub = MidiHub::empty();
        assert!(!hub.has_flkey());
        hub.ports.push("FLkey Mini MIDI".to_string());
        assert!(hub.has_flkey());
    }
}
