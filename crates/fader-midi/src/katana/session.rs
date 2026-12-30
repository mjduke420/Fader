//! A conversation with the amp: asking for its memory, carrying out
//! commands, and noticing what the player changes on the amp or its pedal.

use super::{
    at, bytes_of, is_mk2, message, parse, AmpCommand, AmpEvent, Effect, Knob, Light, Panel,
    AMP_TYPES, KNOB_MAX, NAME_LEN, READ, SLOTS, SLOT_LABELS, WHO_ARE_YOU, WRITE,
};
use std::time::{Duration, Instant};

/// Where messages go to and come from: the MIDI port, or a pretend amp.
pub(super) trait Wire {
    fn send(&mut self, message: &[u8]) -> Result<(), String>;
    /// The next message, or `None` if none comes in time.
    fn receive(&mut self, wait: Duration) -> Option<Vec<u8>>;
}

const PLAYING: u32 = at(0x6000_0000);
const PLAYING_END: u32 = at(0x6001_0000);
const CURRENT_SLOT: u32 = at(0x0001_0000);
/// While on, the amp reports every change made on it.
const REPORT_CHANGES: u32 = at(0x7F00_0001);
const STORE: u32 = at(0x7F00_0104);
const PRESS_VARIATION: u32 = at(0x7F01_0100);
/// The effects' buttons follow in the order of `Effect`.
const PRESS_EFFECT: u32 = at(0x7F01_0101);
const PRESS_TAP: u32 = at(0x7F01_0106);
/// Which effect is on for each button, in the order of `Effect`.
const EFFECT_COLOUR: u32 = PLAYING + 825;
/// The effects' own switches, in the order of `Effect`.
const EFFECT_SWITCH: [u32; 5] = [16, 128, 384, 640, 704];

const fn stored(slot: u8) -> u32 {
    at(0x1000_0000) + slot as u32 * at(0x0001_0000)
}

/// A preset: the bytes of each of `BLOCKS`.
pub type Patch = Vec<Vec<u8>>;

/// The parts of a preset, by where they start and how long they are. The
/// addresses between them hold nothing and do not answer.
pub const BLOCKS: [(u32, usize); 31] = [
    (NAME, NAME_LEN),
    (PREAMP, 72),
    (96, 24),
    (128, 225),
    (384, 225),
    (DELAY, 26),
    (672, 26),
    (704, 91),
    (BUTTONS, 36),
    (STATUS, 18),
    (896, 34),
    (1_024, 34),
    (1_072, 78),
    (1_152, 34),
    (1_200, 78),
    (1_280, 34),
    (1_328, 78),
    (1_408, 34),
    (1_456, 78),
    (1_536, 34),
    (1_584, 78),
    (1_664, 34),
    (1_712, 78),
    (1_792, 34),
    (1_840, 78),
    (1_920, 8),
    (1_928, 2),
    (1_936, 22),
    (1_968, 2),
    (1_976, 2),
    (1_984, 2),
];
const NAME: u32 = 0;
const PREAMP: u32 = 16;
const DELAY: u32 = 640;
const BUTTONS: u32 = 800;
const STATUS: u32 = 848;
/// The parts the panel shows, read again after every change.
const WATCHED: [(u32, usize); 5] = [
    (NAME, NAME_LEN),
    (PREAMP, 72),
    (DELAY, 26),
    (BUTTONS, 36),
    (STATUS, 18),
];

/// How long the amp may take to answer, and how often to ask.
const ANSWER: Duration = Duration::from_millis(800);
const TRIES: usize = 2;
/// Between messages: the amp loses some of them when flooded.
const GAP: Duration = Duration::from_millis(10);
/// A change is read back once the amp has been quiet this long, or after
/// the second of these while a knob is still being turned.
const QUIET: Duration = Duration::from_millis(60);
const KEEP_UP: Duration = Duration::from_millis(200);
/// How long the amp may go on about a preset it loads.
const LOADING: Duration = Duration::from_secs(2);
/// How long it may take to begin.
const BEGINS: Duration = Duration::from_millis(200);
/// How often a quiet amp is asked whether it is still there.
const STILL_THERE: Duration = Duration::from_secs(3);

/// Keeps a copy of a preset about to be replaced; if it cannot, the preset
/// is not replaced.
pub(super) type Keep = Box<dyn FnMut(u8, &str, &Patch) -> Result<(), String> + Send>;

pub(super) struct Session<W: Wire> {
    wire: W,
    keep: Keep,
    panel: Panel,
    /// The watched parts of the stored preset being played.
    original: Patch,
    /// The first change not read back yet, and the last message heard.
    changed: Option<Instant>,
    heard: Instant,
    asked: Instant,
    slot_changed: bool,
    /// Something was stored, so the names may be others.
    stored_changed: bool,
    replaced: Option<(u8, Patch)>,
}

impl<W: Wire> Session<W> {
    /// Finds out who is there and reads the panel.
    pub fn start(mut wire: W, keep: Keep) -> Result<Self, String> {
        wire.send(&WHO_ARE_YOU)?;
        let until = Instant::now() + ANSWER * 2;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            let answer = wire.receive(left).ok_or("the amp does not answer")?;
            match is_mk2(&answer) {
                Some(true) => break,
                Some(false) => return Err("this is not a Katana MkII".into()),
                None => {}
            }
        }
        let now = Instant::now();
        let mut session = Self {
            wire,
            keep,
            panel: Panel::default(),
            original: Patch::new(),
            changed: None,
            heard: now,
            asked: now,
            slot_changed: true,
            stored_changed: true,
            replaced: None,
        };
        session.write(REPORT_CHANGES, &[1])?;
        session.refresh()?;
        Ok(session)
    }

    pub fn panel(&self) -> &Panel {
        &self.panel
    }

    /// Lets go of the amp. Best effort: it may be gone.
    pub fn stop(&mut self) {
        let _ = self.write(REPORT_CHANGES, &[0]);
    }

    /// Listens for a moment. True if the panel has changed.
    pub fn listen(&mut self, wait: Duration) -> Result<bool, String> {
        if let Some(message) = self.wire.receive(wait) {
            self.note(&message);
        }
        if self.asked.elapsed() > STILL_THERE && self.changed.is_none() {
            // Also catches a channel change whose message went missing.
            let slot = self.read(CURRENT_SLOT, 2)?[1];
            if slot != self.panel.slot {
                self.slot_changed = true;
                self.changed = Some(Instant::now());
            }
        }
        let due = self
            .changed
            .is_some_and(|since| self.heard.elapsed() > QUIET || since.elapsed() > KEEP_UP);
        if !due {
            return Ok(false);
        }
        let before = self.panel.clone();
        self.refresh()?;
        Ok(self.panel != before)
    }

    pub fn run(&mut self, command: AmpCommand) -> Result<Option<AmpEvent>, String> {
        match command {
            AmpCommand::Turn(knob, value) => {
                let value = value.min(KNOB_MAX);
                // An effect counts from 1, and 0 is off.
                let raw = match knob {
                    Knob::Effect(_) if value > 0 => value + 1,
                    _ => value,
                };
                self.change(PLAYING + STATUS + knob.place() as u32, &[raw])?;
            }
            AmpCommand::AmpType(kind) => {
                let kind = kind.min(AMP_TYPES.len() as u8 - 1);
                self.change(PLAYING + STATUS, &[kind])?;
            }
            AmpCommand::Variation => self.change(PRESS_VARIATION, &[1])?,
            AmpCommand::Press(effect) => {
                if self.panel.light(effect) == Light::Off {
                    // Its button does nothing while its knob is at 0.
                    self.switch(effect, true)?;
                } else {
                    self.change(PRESS_EFFECT + effect as u32, &[1])?;
                }
            }
            AmpCommand::Pick(effect, Light::Off) => self.switch(effect, false)?,
            AmpCommand::Pick(effect, colour) => {
                self.change(EFFECT_COLOUR + effect as u32, &[colour as u8 - 1])?;
                if self.panel.light(effect) == Light::Off {
                    self.switch(effect, true)?;
                }
            }
            AmpCommand::Tap => self.change(PRESS_TAP, &[1])?,
            AmpCommand::Recall(slot) => self.recall(slot)?,
            AmpCommand::Rename(name) => self.change(PLAYING + NAME, &name_bytes(&name))?,
            AmpCommand::Save(slot) => return self.save(slot).map(Some),
            AmpCommand::UndoSave => return self.undo_save().map(Some),
        }
        Ok(None)
    }

    fn switch(&mut self, effect: Effect, on: bool) -> Result<(), String> {
        self.change(PLAYING + EFFECT_SWITCH[effect as usize], &[u8::from(on)])
    }

    fn recall(&mut self, slot: u8) -> Result<(), String> {
        if usize::from(slot) >= SLOTS {
            return Err("there is no such channel".into());
        }
        self.change(CURRENT_SLOT, &[0, slot])?;
        self.slot_changed = true;
        self.settle();
        self.refresh()
    }

    fn save(&mut self, slot: u8) -> Result<AmpEvent, String> {
        if slot == 0 || usize::from(slot) >= SLOTS {
            return Ok(AmpEvent::Problem("Pick a channel to save on.".into()));
        }
        let label = SLOT_LABELS[usize::from(slot)];
        let old = self.read_patch(stored(slot))?;
        if let Err(e) = (self.keep)(slot, &name_of(&old[0]), &old) {
            return Ok(AmpEvent::Problem(format!(
                "Not saved: {label} could not be copied first ({e})."
            )));
        }
        let wanted = self.read_patch(PLAYING)?;
        self.store(slot)?;
        let done = same_sound(&BLOCKS, &self.read_patch(stored(slot))?, &wanted);
        self.replaced = Some((slot, old));
        self.refresh()?;
        Ok(if done {
            AmpEvent::Saved(slot)
        } else {
            AmpEvent::Problem(format!(
                "{label} does not match what was played. If a knob was moving, save again."
            ))
        })
    }

    fn undo_save(&mut self) -> Result<AmpEvent, String> {
        let Some((slot, old)) = self.replaced.clone() else {
            return Ok(AmpEvent::Problem("There is no save to undo.".into()));
        };
        // Straight into its place, so it is loaded whole, then stored the
        // way the amp does it itself.
        for (&(start, _), data) in BLOCKS.iter().zip(&old) {
            self.write(stored(slot) + start, data)?;
        }
        self.recall(slot)?;
        self.store(slot)?;
        let done = same_sound(&BLOCKS, &self.read_patch(stored(slot))?, &old);
        if done {
            self.replaced = None;
        }
        self.refresh()?;
        Ok(if done {
            AmpEvent::SaveUndone(slot)
        } else {
            AmpEvent::Problem("The old preset did not go back exactly. Try again.".into())
        })
    }

    /// Stores what is playing on a channel, which the amp then plays.
    fn store(&mut self, slot: u8) -> Result<(), String> {
        self.write(STORE, &[0, slot])?;
        self.slot_changed = true;
        self.stored_changed = true;
        self.settle();
        Ok(())
    }

    /// Waits until the amp has finished loading a preset.
    fn settle(&mut self) {
        let start = Instant::now();
        self.listen_for(BEGINS);
        while start.elapsed() < LOADING {
            match self.wire.receive(QUIET) {
                Some(message) => self.note(&message),
                None => return,
            }
        }
    }

    fn listen_for(&mut self, time: Duration) {
        let until = Instant::now() + time;
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            if let Some(message) = self.wire.receive(left) {
                self.note(&message);
            }
        }
    }

    /// Takes in a message nobody asked for: a knob, a button or the pedal.
    fn note(&mut self, message: &[u8]) {
        let Some((address, _)) = parse(message) else {
            return;
        };
        if address == CURRENT_SLOT {
            self.slot_changed = true;
        } else if !(PLAYING..PLAYING_END).contains(&address) {
            return;
        }
        self.heard = Instant::now();
        self.changed.get_or_insert(self.heard);
    }

    fn write(&mut self, address: u32, data: &[u8]) -> Result<(), String> {
        self.wire.send(&message(WRITE, address, data))?;
        std::thread::sleep(GAP);
        Ok(())
    }

    /// Writes something the panel shows, to be read back.
    fn change(&mut self, address: u32, data: &[u8]) -> Result<(), String> {
        self.write(address, data)?;
        self.heard = Instant::now();
        self.changed.get_or_insert(self.heard);
        Ok(())
    }

    fn read(&mut self, address: u32, len: usize) -> Result<Vec<u8>, String> {
        for _ in 0..TRIES {
            self.wire
                .send(&message(READ, address, &bytes_of(len as u32)))?;
            self.asked = Instant::now();
            let until = self.asked + ANSWER;
            // Changes are reported in between, so an answer is only whole
            // when every byte of it has come.
            let mut data: Vec<Option<u8>> = vec![None; len];
            while let Some(left) = until.checked_duration_since(Instant::now()) {
                let Some(message) = self.wire.receive(left) else {
                    break;
                };
                match parse(&message) {
                    Some((from, part)) if (address..address + len as u32).contains(&from) => {
                        let from = (from - address) as usize;
                        for (slot, byte) in data[from..].iter_mut().zip(part) {
                            *slot = Some(*byte);
                        }
                        if part.len() < len {
                            self.note(&message);
                        }
                        if let Some(whole) = data.iter().copied().collect() {
                            return Ok(whole);
                        }
                    }
                    _ => self.note(&message),
                }
            }
        }
        Err("the amp stopped answering".into())
    }

    fn read_parts(&mut self, base: u32, parts: &[(u32, usize)]) -> Result<Patch, String> {
        parts
            .iter()
            .map(|&(start, len)| self.read(base + start, len))
            .collect()
    }

    fn read_patch(&mut self, base: u32) -> Result<Patch, String> {
        self.read_parts(base, &BLOCKS)
    }

    /// Reads the panel, and what is stored if that or the channel changed.
    fn refresh(&mut self) -> Result<(), String> {
        self.changed = None;
        if std::mem::take(&mut self.slot_changed) {
            self.panel.slot = self.read(CURRENT_SLOT, 2)?[1].min(SLOTS as u8 - 1);
            self.original = self.read_parts(stored(self.panel.slot), &WATCHED)?;
        }
        if std::mem::take(&mut self.stored_changed) {
            for slot in 0..SLOTS {
                let name = self.read(stored(slot as u8) + NAME, NAME_LEN)?;
                self.panel.names[slot] = name_of(&name);
            }
        }
        let now = self.read_parts(PLAYING, &WATCHED)?;
        let [name, _, delay, buttons, status] = now.as_slice() else {
            return Ok(());
        };
        let panel = &mut self.panel;
        panel.name = name_of(name);
        panel.delay_ms = u16::from(delay[2]) << 7 | u16::from(delay[3]);
        panel.amp_type = status[0].min(AMP_TYPES.len() as u8 - 1);
        panel.knobs.copy_from_slice(&status[..12]);
        panel.variation = status[12] != 0;
        for effect in Effect::ALL {
            let index = effect as usize;
            panel.lights[index] = Light::from_byte(status[13 + index]);
            panel.kinds[index].copy_from_slice(&buttons[4 + index * 3..][..3]);
        }
        // The panel's own knobs are always as they are.
        panel.edited = panel.slot != 0 && !same_sound(&WATCHED, &now, &self.original);
        panel.undo = self.replaced.as_ref().map(|(slot, _)| *slot);
        Ok(())
    }
}

/// Whether two readings of `parts` sound the same. The status is left out:
/// the amp works it out from the rest, and presets written by an editor can
/// have an old one stored with them.
fn same_sound(parts: &[(u32, usize)], a: &Patch, b: &Patch) -> bool {
    parts
        .iter()
        .zip(a.iter().zip(b))
        .all(|((start, _), (a, b))| *start == STATUS || a == b)
}

fn name_of(bytes: &[u8]) -> String {
    let name: String = bytes
        .iter()
        .map(|&b| {
            if (0x20..0x7f).contains(&b) {
                b as char
            } else {
                ' '
            }
        })
        .collect();
    name.trim_end().to_string()
}

/// A name as the amp keeps it: plain letters, filled up with spaces.
fn name_bytes(name: &str) -> [u8; NAME_LEN] {
    let mut bytes = [b' '; NAME_LEN];
    let letters = name.chars().filter(|c| (' '..='~').contains(c));
    for (byte, letter) in bytes.iter_mut().zip(letters) {
        *byte = letter as u8;
    }
    bytes
}

#[cfg(test)]
#[path = "tests.rs"]
pub(super) mod tests;
