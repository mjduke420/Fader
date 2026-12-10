//! The app's MIDI side: opening the ports, routing pads on the MIDI thread,
//! the message monitor and the controller's pad lights.

use super::*;

impl FaderApp {
    /// Opens every MIDI input. Notes go straight to the engine from the MIDI
    /// thread for low latency, and to the UI for recording and MIDI learn.
    pub fn connect_midi(&mut self) {
        let ring = self.midi_ring.clone();
        let to_ui = self.midi_tx.clone();
        let pads = self.pads.clone();
        self.midi = MidiHub::empty();
        self.daw_link = None;
        self.lights_sent = None;
        self.pad_held = [false; PAD_COUNT];
        self.midi = MidiHub::connect_all(move |daw, message| {
            let play = |message: [u8; 3]| {
                if let Ok(mut ring) = ring.lock() {
                    let _ = ring.push(message);
                }
            };
            let _ = to_ui.send(MidiEvent::Seen { daw, message });
            if let Some(held) = shift_message(message) {
                pads.set_shift(held);
            } else if let Some((pad, velocity)) = pad_hit(daw, message) {
                let _ = to_ui.send(MidiEvent::Pad {
                    pad,
                    pressed: velocity > 0,
                });
                match pad_action(pads.mode(), pads.shift(), pad, velocity) {
                    PadAction::Play(message) => {
                        play(message);
                        let _ = to_ui.send(MidiEvent::Message {
                            daw: false,
                            message,
                        });
                    }
                    PadAction::SwitchMode(mode) => {
                        pads.set_mode(mode);
                        let _ = to_ui.send(MidiEvent::PadMode(mode));
                    }
                    PadAction::Step(pad) => {
                        let _ = to_ui.send(MidiEvent::Step(pad));
                    }
                    PadAction::Nothing => {}
                }
            } else {
                // The DAW port carries buttons, never notes to play.
                if !daw {
                    play(message);
                }
                let _ = to_ui.send(MidiEvent::Message { daw, message });
            }
        });
        if let Some(error) = self.midi.errors.first() {
            self.view.status = error.clone();
        }
        if self.config.flkey_daw_mode {
            match DawLink::open() {
                Ok(link) => self.daw_link = link,
                Err(e) => self.view.status = format!("FLkey DAW mode failed: {e}"),
            }
        }
        let ports = format!("ports: {}", self.midi.ports.join(" | "));
        self.log_midi(&ports);
    }

    /// Adds a line to the MIDI monitor and, when asked for, the log file.
    pub(super) fn log_midi(&mut self, line: &str) {
        if let Some(file) = &mut self.midi_log {
            let _ = writeln!(file, "{line}");
        }
        self.monitor.push_back(line.to_string());
        while self.monitor.len() > MONITOR_LINES {
            self.monitor.pop_front();
        }
    }

    pub fn midi_seen(&mut self, daw: bool, message: [u8; 3]) {
        let port = if daw { "DAW " } else { "MIDI" };
        let [status, first, second] = message;
        self.log_midi(&format!(
            "{port}  {status:02X} {first:02X} {second:02X}   ch {:<2} {first:>3} {second:>3}",
            (status & 0x0F) + 1
        ));
    }

    /// True while a rack channel is still lit from being played.
    pub fn recently_played(&self, channel: usize) -> bool {
        self.played
            .get(&channel)
            .is_some_and(|at| at.elapsed() < FLASH_TIME)
    }

    /// Sends the controller any pad lights that changed since last frame.
    pub(super) fn update_pad_lights(&mut self) {
        let Some(link) = &mut self.daw_link else {
            return;
        };
        let (pattern, selected) = (self.view.pattern, self.view.selected);
        let playhead = (self.shared.playing.load(Ordering::Relaxed) && !self.view.song_mode)
            .then(|| (self.shared.tick.load(Ordering::Relaxed) / TICKS_PER_STEP) as usize);
        let lights = pad_lights(&PadView {
            mode: self.pads.mode(),
            colours: std::array::from_fn(|pad| {
                (pad < self.project.channels.len()).then(|| self.project.channel_colour(pad))
            }),
            selected_colour: self.project.channel_colour(selected),
            steps: std::array::from_fn(|step| self.project.step_on(pattern, selected, step as u32)),
            playhead,
            held: self.pad_held,
        });
        for (pad, &colour) in lights.iter().enumerate() {
            if self.lights_sent.is_none_or(|sent| sent[pad] != colour)
                && link.send(light_message(pad, colour)).is_err()
            {
                // The controller has gone; try again after a rescan.
                self.daw_link = None;
                return;
            }
        }
        self.lights_sent = Some(lights);
    }

    /// Switches what the pads do, and brings up the window they then work on.
    pub fn set_pad_mode(&mut self, mode: PadMode) {
        self.pads.set_mode(mode);
        match mode {
            PadMode::Rack | PadMode::Sequencer => self.view.show_rack = true,
            PadMode::Instrument => self.view.show_channel = true,
        }
        self.view.status = match mode {
            PadMode::Rack => "Pads: channel rack. Each pad plays a channel.",
            PadMode::Instrument => "Pads: instrument. The pads play the selected channel.",
            PadMode::Sequencer => "Pads: sequencer. The pads switch the selected channel's steps.",
        }
        .to_string();
    }
}
