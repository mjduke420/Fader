//! The conversation tried out on a pretend amp, which does what a real
//! Katana-100 MkII was seen to do.

use super::*;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Memory {
    bytes: HashMap<u32, u8>,
    outgoing: VecDeque<Vec<u8>>,
    unplugged: bool,
    /// Loses a byte of whatever is stored.
    faulty: bool,
}

#[derive(Clone, Default)]
pub struct PretendAmp(Rc<RefCell<Memory>>);

impl Memory {
    fn get(&self, address: u32) -> u8 {
        self.bytes.get(&address).copied().unwrap_or(0)
    }

    fn put(&mut self, address: u32, data: &[u8]) {
        for (i, byte) in data.iter().enumerate() {
            self.bytes.insert(address + i as u32, *byte);
        }
    }

    fn say(&mut self, address: u32, data: &[u8]) {
        self.put(address, data);
        self.outgoing.push_back(message(WRITE, address, data));
    }

    fn copy(&mut self, from: u32, to: u32) {
        for (start, len) in BLOCKS {
            for i in start..start + len as u32 {
                let byte = self.get(from + i);
                self.bytes.insert(to + i, byte);
            }
        }
    }

    /// Loads a preset and goes on about it, as the amp does.
    fn load(&mut self, slot: u8) {
        self.say(CURRENT_SLOT, &[0, slot]);
        self.copy(stored(slot), PLAYING);
        for start in (0..1_800).step_by(241) {
            let data: Vec<u8> = (0..241).map(|i| self.get(PLAYING + start + i)).collect();
            self.outgoing
                .push_back(message(WRITE, PLAYING + start, &data));
        }
    }

    fn light(&mut self, effect: usize, on: bool) {
        let colour = self.get(EFFECT_COLOUR + effect as u32) + 1;
        let light = if on { colour } else { 0 };
        self.say(PLAYING + STATUS + 13 + effect as u32, &[light]);
    }

    fn written(&mut self, address: u32, data: &[u8]) {
        let knobs = PLAYING + STATUS + 7..PLAYING + STATUS + 12;
        let presses = PRESS_EFFECT..PRESS_EFFECT + 5;
        if address == CURRENT_SLOT {
            self.load(data[1]);
        } else if address == STORE {
            self.copy(PLAYING, stored(data[1]));
            if self.faulty {
                self.put(stored(data[1]) + PREAMP, &[99]);
            }
            self.load(data[1]);
        } else if address == PRESS_VARIATION {
            let on = self.get(PLAYING + STATUS + 12);
            self.say(PLAYING + STATUS + 12, &[1 - on]);
        } else if presses.contains(&address) {
            let effect = address - PRESS_EFFECT;
            if self.get(PLAYING + STATUS + 13 + effect) > 0 {
                let next = (self.get(EFFECT_COLOUR + effect) + 1) % 3;
                self.say(EFFECT_COLOUR + effect, &[next]);
                self.light(effect as usize, true);
            }
        } else if knobs.contains(&address) && data.len() == 1 {
            self.put(address, data);
            self.light((address - knobs.start) as usize, data[0] > 0);
        } else {
            self.put(address, data);
            // Gain, volume, bass, middle, treble and presence set the preamp.
            let panel_knob = address.wrapping_sub(PLAYING + STATUS + 1) as usize;
            if let Some(place) = [18, 24, 20, 21, 22, 23].get(panel_knob) {
                self.say(PLAYING + PREAMP + place, data);
            }
            if let Some(effect) = EFFECT_SWITCH.iter().position(|s| PLAYING + s == address) {
                if data.len() == 1 {
                    self.light(effect, data[0] > 0);
                }
            }
        }
    }
}

impl Wire for PretendAmp {
    fn send(&mut self, sent: &[u8]) -> Result<(), String> {
        let mut amp = self.0.borrow_mut();
        if amp.unplugged {
            return Ok(());
        }
        if sent == WHO_ARE_YOU {
            let me = [0xF0, 0x7E, 0, 6, 2, 0x41, 0x33, 3, 0, 0, 6, 0, 0, 0, 0xF7];
            amp.outgoing.push_back(me.to_vec());
        } else if let Some((address, data)) = parse(sent) {
            amp.written(address, data);
        } else {
            let address = at(u32::from_be_bytes(sent[8..12].try_into().unwrap()));
            let len = at(u32::from_be_bytes(sent[12..16].try_into().unwrap()));
            let data: Vec<u8> = (0..len).map(|i| amp.get(address + i)).collect();
            amp.outgoing.push_back(message(WRITE, address, &data));
        }
        Ok(())
    }

    fn receive(&mut self, wait: Duration) -> Option<Vec<u8>> {
        let next = self.0.borrow_mut().outgoing.pop_front();
        if next.is_none() {
            std::thread::sleep(wait.min(Duration::from_millis(20)));
        }
        next
    }
}

type Kept = Arc<Mutex<Vec<(u8, String, Patch)>>>;

fn amp() -> PretendAmp {
    PretendAmp::with_presets()
}

impl PretendAmp {
    pub fn with_presets() -> Self {
        let amp = PretendAmp::default();
        {
            let mut memory = amp.0.borrow_mut();
            for slot in 0..SLOTS as u8 {
                let base = stored(slot);
                memory.put(base, &name_bytes(&format!("Preset {slot}")));
                memory.put(base + STATUS, &[slot % 5, 10 + slot, 20, 30, 40, 50, 60]);
                memory.put(base + PREAMP + 18, &[10 + slot]);
                // Chorus, flanger and phaser behind the mod button.
                memory.put(base + BUTTONS + 7, &[29, 20, 19]);
                memory.put(base + DELAY + 2, &[3, 116]);
            }
            memory.put(CURRENT_SLOT, &[0, 2]);
            memory.copy(stored(2), PLAYING);
        }
        amp
    }
}

fn session(amp: &PretendAmp) -> (Session<PretendAmp>, Kept) {
    let kept = Kept::default();
    let copies = Arc::clone(&kept);
    let keep: Keep = Box::new(move |slot, name, patch| {
        copies
            .lock()
            .unwrap()
            .push((slot, name.to_string(), patch.clone()));
        Ok(())
    });
    (Session::start(amp.clone(), keep).unwrap(), kept)
}

fn catch_up(session: &mut Session<PretendAmp>) {
    for _ in 0..30 {
        session.listen(Duration::from_millis(10)).unwrap();
    }
}

fn stored_patch(amp: &PretendAmp, slot: u8) -> Patch {
    let memory = amp.0.borrow();
    BLOCKS
        .iter()
        .map(|&(start, len)| {
            (0..len as u32)
                .map(|i| memory.get(stored(slot) + start + i))
                .collect()
        })
        .collect()
}

#[test]
fn the_panel_is_read_when_the_conversation_starts() {
    let (session, _) = session(&amp());
    let panel = session.panel();
    assert_eq!((panel.slot, panel.name.as_str()), (2, "Preset 2"));
    assert_eq!(panel.names[8], "Preset 8");
    assert_eq!(panel.amp_type, 2);
    assert_eq!(panel.knob(Knob::Gain), Some(12));
    assert_eq!(panel.knob(Knob::Presence), Some(60));
    assert_eq!(panel.delay_ms, 500);
    assert_eq!(panel.kind(Effect::Mod, Light::Red), "Flanger");
    assert!(!panel.edited);
}

#[test]
fn turning_a_knob_changes_the_sound_and_not_the_preset() {
    let amp = amp();
    let (mut session, _) = session(&amp);
    let before = stored_patch(&amp, 2);
    session.run(AmpCommand::Turn(Knob::Gain, 77)).unwrap();
    catch_up(&mut session);
    assert_eq!(session.panel().knob(Knob::Gain), Some(77));
    assert!(session.panel().edited);
    assert_eq!(stored_patch(&amp, 2), before);
    session.run(AmpCommand::Turn(Knob::Gain, 12)).unwrap();
    catch_up(&mut session);
    assert!(!session.panel().edited, "back where it was");
}

#[test]
fn an_effects_button_and_knob_work_as_on_the_amp() {
    let (mut session, _) = session(&amp());
    let light = |s: &Session<PretendAmp>| s.panel().light(Effect::Mod);
    let mut run = |command| {
        session.run(command).unwrap();
        catch_up(&mut session);
        (
            light(&session),
            session.panel().knob(Knob::Effect(Effect::Mod)),
        )
    };
    let knob = Knob::Effect(Effect::Mod);
    assert_eq!(run(AmpCommand::Turn(knob, 40)), (Light::Green, Some(40)));
    assert_eq!(run(AmpCommand::Press(Effect::Mod)).0, Light::Red);
    assert_eq!(run(AmpCommand::Press(Effect::Mod)).0, Light::Yellow);
    assert_eq!(run(AmpCommand::Press(Effect::Mod)).0, Light::Green);
    assert_eq!(run(AmpCommand::Turn(knob, 0)), (Light::Off, Some(0)));
    assert_eq!(run(AmpCommand::Press(Effect::Mod)).0, Light::Green);
    assert_eq!(run(AmpCommand::Pick(Effect::Mod, Light::Off)).0, Light::Off);
    let picked = run(AmpCommand::Pick(Effect::Mod, Light::Yellow));
    assert_eq!(picked.0, Light::Yellow);
}

#[test]
fn a_channel_picked_on_the_pedal_shows_up() {
    let amp = amp();
    let (mut session, _) = session(&amp);
    amp.0.borrow_mut().load(5);
    catch_up(&mut session);
    let panel = session.panel();
    assert_eq!((panel.slot, panel.name.as_str()), (5, "Preset 5"));
    assert!(!panel.edited);
    // And a knob turned on the amp.
    amp.0
        .borrow_mut()
        .say(PLAYING + STATUS + Knob::Bass.place() as u32, &[3]);
    catch_up(&mut session);
    assert_eq!(session.panel().knob(Knob::Bass), Some(3));
}

#[test]
fn old_lights_stored_with_a_preset_do_not_make_it_look_edited() {
    let amp = amp();
    amp.0.borrow_mut().put(stored(4) + STATUS + 13, &[2]);
    let (mut session, _) = session(&amp);
    session.run(AmpCommand::Recall(4)).unwrap();
    // The amp puts them right as it loads.
    amp.0.borrow_mut().say(PLAYING + STATUS + 13, &[0]);
    catch_up(&mut session);
    assert_eq!(session.panel().light(Effect::Booster), Light::Off);
    assert!(!session.panel().edited);
}

#[test]
fn saving_keeps_a_copy_first_and_can_be_undone() {
    let amp = amp();
    let (mut session, kept) = session(&amp);
    let before: Vec<Patch> = (0..9).map(|slot| stored_patch(&amp, slot)).collect();
    session.run(AmpCommand::Turn(Knob::Treble, 91)).unwrap();
    session
        .run(AmpCommand::Rename("Solo é with a very long name".into()))
        .unwrap();
    let saved = session.run(AmpCommand::Save(7)).unwrap();
    assert_eq!(saved, Some(AmpEvent::Saved(7)));
    let panel = session.panel();
    assert_eq!(
        (panel.slot, panel.undo),
        (7, Some(7)),
        "the amp moves there"
    );
    assert_eq!(panel.names[7], "Solo  with a ver");
    assert_eq!(panel.knob(Knob::Treble), Some(91));
    assert!(!panel.edited);
    assert_eq!(
        *kept.lock().unwrap(),
        [(7, "Preset 7".to_string(), before[7].clone())]
    );
    session.run(AmpCommand::Recall(1)).unwrap();
    let undone = session.run(AmpCommand::UndoSave).unwrap();
    assert_eq!(undone, Some(AmpEvent::SaveUndone(7)));
    let after: Vec<Patch> = (0..9).map(|slot| stored_patch(&amp, slot)).collect();
    assert!(after == before, "every preset is as it was");
    assert_eq!(session.panel().undo, None);
}

#[test]
fn nothing_is_replaced_without_a_copy_and_a_bad_save_is_noticed() {
    let amp = amp();
    let full: Keep = Box::new(|_, _, _| Err("disk full".into()));
    let mut session = Session::start(amp.clone(), full).unwrap();
    let before = stored_patch(&amp, 3);
    session.run(AmpCommand::Turn(Knob::Gain, 1)).unwrap();
    let refused = session.run(AmpCommand::Save(3)).unwrap();
    assert!(matches!(refused, Some(AmpEvent::Problem(p)) if p.contains("disk full")));
    assert_eq!(stored_patch(&amp, 3), before);
    // The panel is not a place to save on.
    let refused = session.run(AmpCommand::Save(0)).unwrap();
    assert!(matches!(refused, Some(AmpEvent::Problem(_))));

    let (mut session, _) = self::session(&amp);
    amp.0.borrow_mut().faulty = true;
    let bad = session.run(AmpCommand::Save(3)).unwrap();
    assert!(matches!(bad, Some(AmpEvent::Problem(_))), "{bad:?}");
    assert_eq!(session.panel().undo, Some(3), "it can still be put back");
}

#[test]
fn an_amp_that_is_switched_off_is_noticed() {
    let amp = amp();
    let (mut session, _) = session(&amp);
    amp.0.borrow_mut().unplugged = true;
    session.asked = Instant::now() - STILL_THERE * 2;
    assert!(session.listen(Duration::ZERO).is_err());
}
