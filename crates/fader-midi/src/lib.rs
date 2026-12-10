//! MIDI input: connects to every input port and forwards short messages.
//! Controllers are handled as standard class-compliant MIDI devices.

mod mapping;

pub use mapping::{realtime, Binding, MidiMap, Realtime, Source, Target};

use midir::{Ignore, MidiInput, MidiInputConnection};

const CLIENT_NAME: &str = "Fader";
const MIDI_CLOCK: u8 = 0xF8;
/// ALSA's loopback port; listening to it would echo our own output.
const LOOPBACK_PORT: &str = "Midi Through";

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
    /// three bytes.
    pub fn connect_all<F>(on_message: F) -> Self
    where
        F: Fn([u8; 3]) + Send + Clone + 'static,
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
            let opened = MidiInput::new(CLIENT_NAME)
                .map_err(|e| e.to_string())
                .and_then(|mut input| {
                    input.ignore(Ignore::SysexAndActiveSense);
                    input
                        .connect(
                            &port,
                            "fader-in",
                            move |_, bytes, _| forward(bytes, &callback),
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
        self.ports
            .iter()
            .any(|p| p.to_lowercase().contains("flkey"))
    }
}

fn forward(bytes: &[u8], on_message: &impl Fn([u8; 3])) {
    if let Some(message) = short_message(bytes) {
        on_message(message);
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
    fn flkey_is_recognised_by_port_name() {
        let mut hub = MidiHub::empty();
        assert!(!hub.has_flkey());
        hub.ports.push("FLkey Mini MIDI".to_string());
        assert!(hub.has_flkey());
    }
}
