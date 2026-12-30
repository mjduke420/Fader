//! Keeps a conversation with the amp going on a thread of its own, and
//! finds the amp again when it is switched off and on.

use super::session::{Keep, Session, Wire};
use super::{AmpCommand, AmpEvent, Patch};
use midir::{Ignore, MidiInput, MidiInputConnection, MidiOutput, MidiOutputConnection};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::thread::JoinHandle;
use std::time::Duration;

const CLIENT_NAME: &str = "Fader amp panel";
const AMP_NAME: &str = "KATANA";
/// How often to look for an amp that is not there.
const LOOK_AGAIN: Duration = Duration::from_secs(2);
/// The longest a command waits while listening to the amp.
const LISTEN: Duration = Duration::from_millis(10);

/// The amp, as long as this is held.
pub struct KatanaLink {
    commands: Option<Sender<AmpCommand>>,
    events: Receiver<AmpEvent>,
    thread: Option<JoinHandle<()>>,
}

impl KatanaLink {
    /// Starts looking for the amp. `keep` stores a copy of a preset (its
    /// channel, name and contents) before it is replaced.
    pub fn open<K>(keep: K) -> Result<Self, String>
    where
        K: FnMut(u8, &str, &Patch) -> Result<(), String> + Send + Clone + 'static,
    {
        let (commands, orders) = channel();
        let (news, events) = channel();
        let thread = std::thread::Builder::new()
            .name("fader-amp".into())
            .spawn(move || run(&orders, &news, open_port, || Box::new(keep.clone())))
            .map_err(|e| format!("could not start talking to the amp: {e}"))?;
        Ok(Self {
            commands: Some(commands),
            events,
            thread: Some(thread),
        })
    }

    pub fn send(&self, command: AmpCommand) {
        if let Some(commands) = &self.commands {
            // Only fails if the thread has ended, which the panel shows.
            let _ = commands.send(command);
        }
    }

    /// What has happened since the last call.
    pub fn news(&self) -> impl Iterator<Item = AmpEvent> + '_ {
        self.events.try_iter()
    }
}

impl Drop for KatanaLink {
    fn drop(&mut self) {
        // The thread says goodbye to the amp once nobody can send to it.
        self.commands = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run<W: Wire>(
    orders: &Receiver<AmpCommand>,
    news: &Sender<AmpEvent>,
    open: impl Fn() -> Result<Option<W>, String>,
    keep: impl Fn() -> Keep,
) {
    let mut last = None;
    loop {
        let gone = match open() {
            Ok(Some(wire)) => match Session::start(wire, keep()) {
                Ok(session) => {
                    last = None;
                    match serve(session, orders, news) {
                        Ok(()) => return,
                        Err(e) => e,
                    }
                }
                Err(e) => e,
            },
            Ok(None) => "no Katana is plugged in".to_string(),
            Err(e) => e,
        };
        if last.as_ref() != Some(&gone) {
            let _ = news.send(AmpEvent::Gone(gone.clone()));
            last = Some(gone);
        }
        // Whatever is asked of an amp that is not there is dropped.
        let until = std::time::Instant::now() + LOOK_AGAIN;
        loop {
            let left = until.saturating_duration_since(std::time::Instant::now());
            match orders.recv_timeout(left) {
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

/// Talks to the amp until nobody is interested any more, or it is gone.
fn serve<W: Wire>(
    mut session: Session<W>,
    orders: &Receiver<AmpCommand>,
    news: &Sender<AmpEvent>,
) -> Result<(), String> {
    let tell = |session: &Session<W>| {
        let _ = news.send(AmpEvent::Panel(Box::new(session.panel().clone())));
    };
    tell(&session);
    loop {
        let mut waiting = Vec::new();
        loop {
            match orders.try_recv() {
                Ok(command) => waiting.push(command),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    session.stop();
                    return Ok(());
                }
            }
        }
        for command in latest(waiting) {
            let before = session.panel().clone();
            let event = session.run(command)?;
            // The panel first, so the news is about what is shown.
            if *session.panel() != before {
                tell(&session);
            }
            if let Some(event) = event {
                let _ = news.send(event);
            }
        }
        if session.listen(LISTEN)? {
            tell(&session);
        }
    }
}

/// Leaves out turns of a knob that are followed directly by another turn of
/// the same one (the amp type is one too), so a quick drag does not queue up.
fn latest(commands: Vec<AmpCommand>) -> Vec<AmpCommand> {
    let mut kept: Vec<AmpCommand> = Vec::with_capacity(commands.len());
    for command in commands {
        match (kept.last_mut(), &command) {
            (Some(AmpCommand::Turn(last, value)), AmpCommand::Turn(knob, new)) if last == knob => {
                *value = *new;
            }
            (Some(AmpCommand::AmpType(last)), AmpCommand::AmpType(new)) => *last = *new,
            _ => kept.push(command),
        }
    }
    kept
}

struct Port {
    output: MidiOutputConnection,
    messages: Receiver<Vec<u8>>,
    _input: MidiInputConnection<()>,
}

impl Wire for Port {
    fn send(&mut self, message: &[u8]) -> Result<(), String> {
        self.output.send(message).map_err(|e| e.to_string())
    }

    fn receive(&mut self, wait: Duration) -> Option<Vec<u8>> {
        self.messages.recv_timeout(wait).ok()
    }
}

/// The amp's first MIDI port, which is the one that answers.
fn open_port() -> Result<Option<Port>, String> {
    let output = MidiOutput::new(CLIENT_NAME).map_err(|e| e.to_string())?;
    let mut input = MidiInput::new(CLIENT_NAME).map_err(|e| e.to_string())?;
    // System exclusive messages are all that matters here.
    input.ignore(Ignore::TimeAndActiveSense);
    let is_amp = |name: Result<String, _>| name.is_ok_and(|n: String| n.contains(AMP_NAME));
    let to = output
        .ports()
        .into_iter()
        .find(|port| is_amp(output.port_name(port)));
    let from = input
        .ports()
        .into_iter()
        .find(|port| is_amp(input.port_name(port)));
    let (Some(to), Some(from)) = (to, from) else {
        return Ok(None);
    };
    let (sender, messages) = channel();
    let input = input
        .connect(
            &from,
            "fader-amp-in",
            move |_, bytes, _| {
                let _ = sender.send(bytes.to_vec());
            },
            (),
        )
        .map_err(|e| e.to_string())?;
    let output = output
        .connect(&to, "fader-amp-out")
        .map_err(|e| e.to_string())?;
    Ok(Some(Port {
        output,
        messages,
        _input: input,
    }))
}

#[cfg(test)]
mod tests {
    use super::super::{Effect, Knob};
    use super::*;

    #[test]
    fn a_quick_drag_does_not_queue_up_but_order_is_kept() {
        use AmpCommand::{Save, Turn};
        let commands = vec![
            Turn(Knob::Gain, 1),
            Turn(Knob::Gain, 2),
            Turn(Knob::Bass, 5),
            Turn(Knob::Gain, 3),
            Save(1),
            Turn(Knob::Gain, 4),
        ];
        let kept = vec![
            Turn(Knob::Gain, 2),
            Turn(Knob::Bass, 5),
            Turn(Knob::Gain, 3),
            Save(1),
            Turn(Knob::Gain, 4),
        ];
        assert_eq!(latest(commands), kept, "a save stores what came before it");
    }

    #[test]
    fn a_recall_and_a_save_are_told_and_closing_ends_the_thread() {
        use super::super::session::tests::PretendAmp;
        let (commands, orders) = channel();
        let (news, events) = channel();
        let thread = std::thread::spawn(move || {
            let open = || Ok(Some(PretendAmp::with_presets()));
            run(&orders, &news, open, || Box::new(|_, _, _| Ok(())));
        });
        let next = || events.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(next(), AmpEvent::Panel(p) if p.slot == 2));
        commands.send(AmpCommand::Recall(6)).unwrap();
        assert!(matches!(next(), AmpEvent::Panel(p) if p.slot == 6));
        commands.send(AmpCommand::Save(4)).unwrap();
        assert!(matches!(next(), AmpEvent::Panel(p) if p.slot == 4));
        assert_eq!(next(), AmpEvent::Saved(4));
        drop(commands);
        thread.join().unwrap();
    }

    /// Saves a changed B4 on the real amp and undoes it:
    /// `cargo test -p fader-midi -- --ignored b4 --nocapture`
    #[test]
    #[ignore = "writes to a Katana MkII on USB"]
    fn a_real_katana_saves_b4_and_gets_it_back() {
        use std::sync::{Arc, Mutex};
        let kept = Arc::new(Mutex::new(Vec::new()));
        let copies = Arc::clone(&kept);
        let link = KatanaLink::open(move |slot, name: &str, patch: &Patch| {
            copies
                .lock()
                .unwrap()
                .push((slot, name.to_string(), patch.clone()));
            Ok(())
        })
        .unwrap();
        let next = |wanted: &dyn Fn(&AmpEvent) -> bool| loop {
            let event = link.events.recv_timeout(Duration::from_secs(8)).unwrap();
            assert!(!matches!(event, AmpEvent::Problem(_)), "{event:?}");
            if wanted(&event) {
                return event;
            }
        };
        let AmpEvent::Panel(first) = next(&|e| matches!(e, AmpEvent::Panel(_))) else {
            unreachable!()
        };
        if first.slot != 8 {
            link.send(AmpCommand::Recall(8));
            next(&|e| matches!(e, AmpEvent::Panel(p) if p.slot == 8));
        }
        link.send(AmpCommand::Turn(Knob::Bass, 33));
        next(&|e| matches!(e, AmpEvent::Panel(p) if p.edited));
        link.send(AmpCommand::Save(8));
        next(&|e| *e == AmpEvent::Saved(8));
        link.send(AmpCommand::Recall(7));
        next(&|e| matches!(e, AmpEvent::Panel(p) if p.slot == 7));
        link.send(AmpCommand::Recall(8));
        next(&|e| matches!(e, AmpEvent::Panel(p) if p.slot == 8 && p.knob(Knob::Bass) == Some(33)));
        link.send(AmpCommand::UndoSave);
        next(&|e| *e == AmpEvent::SaveUndone(8));
        assert_eq!(kept.lock().unwrap().len(), 1);
        link.send(AmpCommand::Recall(first.slot));
        if first.slot != 8 {
            next(&|e| matches!(e, AmpEvent::Panel(p) if p.slot == first.slot));
        }
    }

    /// Turns each knob on the real amp a little and back, without storing
    /// anything: `cargo test -p fader-midi -- --ignored katana --nocapture`
    #[test]
    #[ignore = "needs a Katana MkII on USB"]
    fn a_real_katana_follows_and_goes_back() {
        let link = KatanaLink::open(|_, _, _| Err("this test stores nothing".into())).unwrap();
        let next = |what: &str, wanted: &dyn Fn(&super::super::Panel) -> bool| {
            let start = std::time::Instant::now();
            loop {
                match link.events.recv_timeout(Duration::from_secs(5)) {
                    Ok(AmpEvent::Panel(panel)) if wanted(&panel) => {
                        println!("{what}: {:?}", start.elapsed());
                        return panel;
                    }
                    Ok(AmpEvent::Panel(_)) => {}
                    other => panic!("{what}: {other:?}"),
                }
            }
        };
        let first = next("connected", &|_| true);
        println!("{first:#?}");
        for knob in [Knob::Gain, Knob::Bass, Knob::Presence] {
            let was = first.knob(knob).unwrap();
            let moved = if was > 50 { was - 5 } else { was + 5 };
            link.send(AmpCommand::Turn(knob, moved));
            next("turned", &|p| p.knob(knob) == Some(moved));
            link.send(AmpCommand::Turn(knob, was));
            next("back", &|p| p.knob(knob) == Some(was));
        }
        for slot in [(first.slot + 1) % 9, (first.slot + 5) % 9, first.slot] {
            link.send(AmpCommand::Recall(slot));
            let panel = next("recalled", &|p| p.slot == slot);
            assert!(!panel.edited, "a preset just recalled is as stored");
            println!("  {} {:?}", panel.name, panel.light(Effect::Delay));
        }
    }
}
