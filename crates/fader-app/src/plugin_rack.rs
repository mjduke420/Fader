//! The plugins playing the project's channels: loading them when a channel
//! needs one, keeping their settings in step with the project (so saving and
//! undo cover them), and shutting them down on the thread that started them.

use fader_core::{Instrument, PluginParams, PluginState, Project};
use fader_engine::{Command, Garbage, PluginSlot};
use fader_plugin::{scan, Found, Param, Plugin, Sound};
use rtrb::{Consumer, Producer};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

/// How long after the last change a plugin's settings are copied into the
/// project. A plugin that is playing changes sounds in the background, so
/// asking straight away would get the old one.
const SETTLE: Duration = Duration::from_millis(400);
/// Longest to wait for the audio thread to give plugins back when closing.
const GOODBYE: Duration = Duration::from_millis(500);

pub struct Running {
    uid: u64,
    id: String,
    plugin: Plugin,
    pub params: Vec<Param>,
    /// Its settings when new, for a project that has none saved.
    fresh: PluginState,
    /// Its settings as the project last had them.
    settings: PluginState,
    /// When it was last changed here, until the project has the change.
    changed: Option<Instant>,
    /// The sound picked last, until the project has it.
    picked: Option<String>,
    /// Waiting to come back from the engine to be started again.
    restarting: bool,
}

impl Running {
    pub fn set_param(&mut self, index: usize, value: f64) {
        if let Some(param) = self.params.get_mut(index) {
            param.value = value;
            self.plugin.set_param(param.id, value);
            self.changed = Some(Instant::now());
        }
    }

    pub fn param_text(&mut self, index: usize) -> Option<String> {
        let param = self.params.get(index)?;
        self.plugin.param_text(param.id, param.value)
    }

    /// The sound being changed to, before the project has it.
    pub fn picked(&self) -> Option<&str> {
        self.picked.as_deref()
    }

    pub fn load_sound(&mut self, sound: &Sound) -> Result<(), String> {
        self.plugin.load_sound(sound)?;
        self.picked = Some(sound.name.clone());
        self.changed = Some(Instant::now());
        Ok(())
    }

    /// Puts the project's settings into the plugin.
    fn follow(&mut self, wanted: &PluginState) -> Result<(), String> {
        let state = if wanted.is_empty() {
            &self.fresh
        } else {
            wanted
        };
        let done = self.plugin.restore(state.bytes());
        // Not tried again every frame if it fails.
        self.settings = wanted.clone();
        self.changed = None;
        self.picked = None;
        self.params = self.plugin.params();
        done
    }

    /// Copies the plugin's settings into the project.
    fn settle(&mut self, params: &mut PluginParams) -> Result<(), String> {
        self.changed = None;
        self.plugin.poll();
        self.params = self.plugin.params();
        let state = PluginState::new(self.plugin.save()?);
        self.settings = state.clone();
        params.state = state;
        if let Some(sound) = self.picked.take() {
            params.sound = sound;
        }
        Ok(())
    }
}

type Scan = (Vec<Found>, Vec<String>);

#[derive(Default)]
pub struct PluginRack {
    scan: Option<Receiver<Scan>>,
    pub found: Vec<Found>,
    /// Plugin files that would not open, and why.
    pub problems: Vec<String>,
    running: Vec<Running>,
    /// Taken off the project, waiting for the engine to let go of them.
    leaving: Vec<Running>,
    /// Channels whose plugin would not load, so it is not tried every frame.
    failed: Vec<(u64, String, String)>,
    /// What is typed and chosen in the plugin panel.
    pub view: crate::plugin_panel::PanelView,
}

pub fn params_mut(project: &mut Project) -> impl Iterator<Item = &mut PluginParams> {
    project
        .channels
        .iter_mut()
        .filter_map(|c| match &mut c.instrument {
            Instrument::Plugin(plugin) => Some(plugin),
            _ => None,
        })
}

impl PluginRack {
    /// Looks for installed plugins, in the background.
    pub fn look(&mut self) {
        let (sender, receiver) = channel();
        self.scan = Some(receiver);
        self.failed.clear();
        std::thread::spawn(move || {
            let result = match std::env::current_exe() {
                Ok(fader) => scan::installed(&fader),
                Err(e) => (Vec::new(), vec![format!("Could not look for plugins: {e}")]),
            };
            // The window may have closed; nothing is waiting then.
            let _ = sender.send(result);
        });
    }

    pub fn looking(&self) -> bool {
        self.scan.is_some()
    }

    pub fn get(&mut self, uid: u64) -> Option<&mut Running> {
        self.running.iter_mut().find(|r| r.uid == uid)
    }

    /// Why a channel's plugin is not playing, if it failed.
    pub fn failure(&self, uid: u64) -> Option<&str> {
        let mut failed = self.failed.iter();
        failed.find(|f| f.0 == uid).map(|f| f.2.as_str())
    }

    /// Makes the running plugins match the project's channels, and the
    /// project's copy of their settings match them. `editing` while a mouse
    /// button is held, so a whole drag is one undo step. Returns news for
    /// the status line.
    pub fn sync(
        &mut self,
        project: &mut Project,
        commands: &mut Producer<Command>,
        rate: u32,
        editing: bool,
    ) -> Option<String> {
        let mut news = None;
        if let Some(scan) = &self.scan {
            if let Ok((found, problems)) = scan.try_recv() {
                self.scan = None;
                news = problems.first().cloned();
                (self.found, self.problems) = (found, problems);
            }
        }
        // Plugins no channel wants any more.
        let wanted: Vec<(u64, String)> =
            params_mut(project).map(|p| (p.uid, p.id.clone())).collect();
        let mut index = 0;
        while index < self.running.len() {
            let running = &self.running[index];
            let keep = wanted
                .iter()
                .any(|(uid, id)| *uid == running.uid && *id == running.id);
            // One on its way back to be restarted leaves once it is here.
            if keep || running.restarting {
                index += 1;
            } else if commands.push(Command::RemovePlugin(running.uid)).is_ok() {
                self.leaving.push(self.running.remove(index));
            } else {
                break;
            }
        }
        self.failed
            .retain(|(uid, id, _)| wanted.iter().any(|(u, i)| u == uid && i == id));
        for params in params_mut(project) {
            if let Err(e) = self.sync_one(params, commands, rate, editing) {
                news = Some(e);
            }
        }
        news
    }

    fn sync_one(
        &mut self,
        params: &mut PluginParams,
        commands: &mut Producer<Command>,
        rate: u32,
        editing: bool,
    ) -> Result<(), String> {
        let Some(running) = self.running.iter_mut().find(|r| r.uid == params.uid) else {
            let tried = self.failed.iter().any(|f| f.0 == params.uid);
            if tried || self.looking() || commands.slots() == 0 {
                return Ok(());
            }
            let started = self.start(params, rate).map(|(running, slot)| {
                self.running.push(running);
                // There was room above, and only this thread fills it.
                let _ = commands.push(Command::AddPlugin(slot));
            });
            if let Err(e) = &started {
                self.failed.push((params.uid, params.id.clone(), e.clone()));
            }
            return started;
        };
        let news = running.plugin.poll();
        if news.restart && !running.restarting {
            running.restarting = commands.push(Command::RemovePlugin(running.uid)).is_ok();
        }
        if params.state != running.settings {
            // Undo, or another project.
            return running
                .follow(&params.state)
                .map_err(|e| format!("{} lost its settings: {e}", params.name));
        }
        if running.changed.is_some_and(|at| at.elapsed() >= SETTLE) && !editing {
            return running
                .settle(params)
                .map_err(|e| format!("Could not keep {}'s settings: {e}", params.name));
        }
        if news.values && running.changed.is_none() {
            running.params = running.plugin.params();
        }
        Ok(())
    }

    fn found(&self, params: &PluginParams) -> Result<&Found, String> {
        self.found
            .iter()
            .find(|f| f.id == params.id)
            .ok_or_else(|| format!("{} is not installed on this computer", params.name))
    }

    /// A new copy of a channel's plugin with the channel's settings.
    fn start(
        &self,
        params: &PluginParams,
        rate: u32,
    ) -> Result<(Running, Box<PluginSlot>), String> {
        let mut plugin = Plugin::load(self.found(params)?, rate)?;
        let fresh = PluginState::new(plugin.save().unwrap_or_default());
        if !params.state.is_empty() {
            plugin
                .restore(params.state.bytes())
                .map_err(|e| format!("{} would not take its settings: {e}", params.name))?;
        }
        let node = plugin.start()?;
        let running = Running {
            uid: params.uid,
            id: params.id.clone(),
            params: plugin.params(),
            plugin,
            fresh,
            settings: params.state.clone(),
            changed: None,
            picked: None,
            restarting: false,
        };
        Ok((running, Box::new(PluginSlot::new(params.uid, node))))
    }

    /// Shuts down, or starts again, a plugin the engine has let go of.
    pub fn returned(&mut self, slot: PluginSlot, commands: &mut Producer<Command>) {
        let uid = slot.uid();
        if let Some(index) = self.leaving.iter().position(|r| r.uid == uid) {
            let mut running = self.leaving.remove(index);
            running.plugin.stop(slot.into_node());
        } else if let Some(running) = self.running.iter_mut().find(|r| r.uid == uid) {
            running.plugin.stop(slot.into_node());
            running.restarting = false;
            match running.plugin.start() {
                Ok(node) => {
                    running.params = running.plugin.params();
                    let _ = commands.push(Command::add_plugin(uid, node));
                }
                Err(e) => {
                    let failed = (uid, running.id.clone(), e);
                    self.running.retain(|r| r.uid != uid);
                    self.failed.push(failed);
                }
            }
        }
    }

    /// Makes sure the project has every plugin's latest settings, before it
    /// is saved or exported.
    pub fn settle(&mut self, project: &mut Project) {
        for params in params_mut(project) {
            let Some(running) = self.get(params.uid) else {
                continue;
            };
            if let Some(changed) = running.changed {
                std::thread::sleep(SETTLE.saturating_sub(changed.elapsed()));
                if let Err(e) = running.settle(params) {
                    eprintln!("could not keep {}'s settings: {e}", params.name);
                }
            }
        }
    }

    /// Copies of the project's plugins to render it with at `rate`, and what
    /// is missing. Hand the slots back to [`Offline::stop`].
    #[allow(clippy::vec_box)]
    pub fn offline(&self, project: &mut Project, rate: u32) -> (Offline, Vec<Box<PluginSlot>>) {
        let mut offline = Offline::default();
        let mut slots = Vec::new();
        for params in params_mut(project) {
            match self.start(params, rate) {
                Ok((running, slot)) => {
                    offline.running.push(running);
                    slots.push(slot);
                }
                Err(e) => offline.missing.push(e),
            }
        }
        (offline, slots)
    }

    /// Shuts every plugin down before Fader closes.
    pub fn close(&mut self, commands: &mut Producer<Command>, garbage: &mut Consumer<Garbage>) {
        for running in std::mem::take(&mut self.running) {
            if !running.restarting && commands.push(Command::RemovePlugin(running.uid)).is_err() {
                std::mem::forget(running);
                continue;
            }
            self.leaving.push(running);
        }
        let started = Instant::now();
        while !self.leaving.is_empty() && started.elapsed() < GOODBYE {
            match garbage.pop() {
                Ok(Garbage::Plugin(slot)) => self.returned(*slot, commands),
                Ok(_) => {}
                Err(_) => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        // Shutting down a plugin the engine still holds could crash; Fader
        // is closing, so what is left goes with it.
        std::mem::take(&mut self.leaving)
            .into_iter()
            .for_each(std::mem::forget);
    }
}

/// Plugins started just to render a file.
#[derive(Default)]
pub struct Offline {
    running: Vec<Running>,
    /// What is missing from the result, for the status line.
    pub missing: Vec<String>,
}

impl Offline {
    #[allow(clippy::vec_box)]
    pub fn stop(mut self, slots: Vec<Box<PluginSlot>>) {
        for slot in slots {
            if let Some(running) = self.running.iter_mut().find(|r| r.uid == slot.uid()) {
                running.plugin.stop(slot.into_node());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fader_core::{Channel, Note};
    use fader_engine::{render_with_plugins, Engine, EngineHandle, Shared, Snapshot};
    use std::sync::Arc;

    const RATE: u32 = 48_000;

    /// The rack with an engine that is run by hand.
    struct Bench {
        rack: PluginRack,
        project: Project,
        engine: Engine,
        handle: EngineHandle,
    }

    impl Bench {
        /// What Fader does each frame, for `ms` of sound and time.
        fn run(&mut self, ms: u64) -> f32 {
            let mut peak = 0.0f32;
            for _ in 0..ms.div_ceil(10) {
                let rack = &mut self.rack;
                rack.sync(&mut self.project, &mut self.handle.commands, RATE, false);
                let samples = vec![None; self.project.channels.len()];
                let snapshot = Box::new(Snapshot::new(self.project.clone(), samples));
                let commands = &mut self.handle.commands;
                commands.push(Command::SetSnapshot(snapshot)).ok();
                let mut out = [0.0; 960];
                self.engine.process(&mut out);
                peak = out.iter().fold(peak, |p, x| p.max(x.abs()));
                while let Ok(item) = self.handle.garbage.pop() {
                    if let Garbage::Plugin(slot) = item {
                        rack.returned(*slot, commands);
                    }
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            peak
        }

        fn params(&mut self) -> &mut PluginParams {
            params_mut(&mut self.project).next().unwrap()
        }

        fn values(&mut self) -> Vec<f64> {
            let params = &self.rack.running[0].params;
            params.iter().map(|p| p.value).collect()
        }
    }

    fn bench(found: Vec<Found>) -> Bench {
        let (engine, handle) = Engine::new(RATE, Arc::new(Shared::new()));
        let mut project = Project::new();
        let (id, name) = found
            .first()
            .map_or(("gone", "Gone"), |f| (f.id.as_str(), f.name.as_str()));
        project.add_channel(Channel::plugin("Lead", id, name));
        project.sanitize();
        *project.patterns[0].notes_mut(0) = vec![Note {
            start: 0,
            len: 96,
            pitch: 57,
            vel: 110,
            pan: 0.0,
            slide: false,
        }];
        let rack = PluginRack {
            found,
            ..Default::default()
        };
        Bench {
            rack,
            project,
            engine,
            handle,
        }
    }

    #[test]
    fn a_missing_plugin_is_reported_once_and_keeps_its_settings() {
        let mut bench = bench(Vec::new());
        let state = PluginState::new(vec![1, 2, 3]);
        bench.params().state = state.clone();
        let commands = &mut bench.handle.commands;
        let news = bench.rack.sync(&mut bench.project, commands, RATE, false);
        assert!(news.unwrap().contains("Gone is not installed"));
        let news = bench.rack.sync(&mut bench.project, commands, RATE, false);
        assert_eq!(news, None);
        assert!(bench.rack.failure(1).is_some());
        assert!(bench.params().state == state);
        let (offline, slots) = bench.rack.offline(&mut bench.project, RATE);
        assert_eq!((offline.missing.len(), slots.len()), (1, 0));
    }

    /// Needs Surge XT: see `fader-plugin/tests/real_plugin.rs`.
    #[test]
    #[ignore = "needs a real plugin"]
    fn a_real_plugin_follows_the_project() {
        let file = std::env::var("FADER_TEST_CLAP").expect("set FADER_TEST_CLAP");
        let said = scan::answer(file.as_ref());
        let found: Result<Vec<Found>, String> =
            serde_json::from_str(said.split_once(' ').unwrap().1).unwrap();
        let mut bench = bench(found.unwrap());
        let before = bench.project.clone();

        // It loads, plays, and does not touch the project by itself.
        let on = Command::NoteOn {
            channel: 0,
            pitch: 60,
            vel: 100,
        };
        bench.run(50);
        bench.handle.commands.push(on).ok();
        assert!(bench.run(600) > 0.01, "heard");
        assert!(bench.project == before, "no undo step from just playing");
        let fresh = bench.values();

        // A sound reaches the project in one step, once it has settled.
        let sounds = bench.rack.found[0].sounds.clone();
        let pad = sounds.iter().find(|s| s.category == "Pads").unwrap();
        bench.rack.running[0].load_sound(pad).unwrap();
        bench.run(100);
        assert!(bench.project == before, "not yet");
        bench.run(600);
        assert_eq!(bench.params().sound, pad.name);
        assert!(bench.params().state.bytes().len() > 1000);
        let padded = bench.project.clone();
        let pad_values = bench.values();
        assert_ne!(pad_values, fresh);
        bench.run(600);
        assert!(bench.project == padded, "and stays put");

        // Undo and redo.
        bench.project = before.clone();
        bench.run(600);
        assert_eq!(bench.values(), fresh);
        assert!(bench.project == before);
        bench.project = padded.clone();
        bench.run(600);
        assert_eq!(bench.values(), pad_values);

        // A control moved just before saving is saved.
        let index = (0..pad_values.len())
            .find(|&i| bench.rack.running[0].params[i].name == "Global Volume")
            .unwrap();
        bench.rack.running[0].set_param(index, 0.5);
        bench.run(30);
        bench.rack.settle(&mut bench.project);
        let saved = Project::from_json(&bench.project.to_json().unwrap()).unwrap();
        assert!((bench.values()[index] - 0.5).abs() < 1e-6);

        // Removed, brought back, and started again when it asks.
        bench.project.channels.clear();
        bench.run(100);
        assert!(bench.rack.running.is_empty() && bench.rack.leaving.is_empty());
        bench.project = saved.clone();
        bench.run(100);
        assert!(
            (bench.values()[index] - 0.5).abs() < 1e-6,
            "as it was saved"
        );
        bench.rack.running[0].restarting = true;
        let commands = &mut bench.handle.commands;
        commands.push(Command::RemovePlugin(1)).ok();
        bench.run(100);
        assert!(!bench.rack.running[0].restarting);
        let tap = Command::NoteOn {
            channel: 0,
            pitch: 64,
            vel: 100,
        };
        bench.handle.commands.push(tap).ok();
        assert!(bench.run(600) > 0.001, "plays after a restart");

        // Export has a copy of its own, right from the first note.
        let (offline, slots) = bench.rack.offline(&mut bench.project, 44_100);
        assert!(offline.missing.is_empty());
        let snapshot = Snapshot::new(bench.project.clone(), vec![None]);
        let (audio, slots) = render_with_plugins(snapshot, 44_100, false, 0, 1.0, slots);
        offline.stop(slots);
        assert!(audio.iter().any(|x| x.abs() > 0.005));

        // Closing waits for the engine, which runs on its own thread.
        let Bench {
            mut rack,
            mut engine,
            mut handle,
            ..
        } = bench;
        let audio = std::thread::spawn(move || {
            for _ in 0..60 {
                engine.process(&mut [0.0; 960]);
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let started = Instant::now();
        rack.close(&mut handle.commands, &mut handle.garbage);
        assert!(started.elapsed() < GOODBYE, "nothing was left behind");
        audio.join().unwrap();
    }
}
