//! One running copy of a plugin, seen from the interface's thread.

use crate::node::Node;
use crate::scan::{host_info, open, Found, Sound};
use clack_extensions::audio_ports::{AudioPortInfoBuffer, PluginAudioPorts};
use clack_extensions::note_ports::{NoteDialect, NotePortInfoBuffer, PluginNotePorts};
use clack_extensions::params::{
    HostParams, HostParamsImplMainThread, HostParamsImplShared, ParamClearFlags, ParamInfoBuffer,
    ParamInfoFlags, ParamRescanFlags, PluginParams,
};
use clack_extensions::preset_discovery::prelude::*;
use clack_extensions::preset_discovery::{HostPresetLoadImpl, PresetLoadError};
use clack_extensions::state::{HostState, HostStateImpl, PluginState};
use clack_host::prelude::*;
use fader_engine::{PluginNode, MAX_PLUGIN_FRAMES};
use rtrb::{Producer, RingBuffer};
use std::any::Any;
use std::ffi::{CStr, CString};
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

/// Control changes that can wait for the audio thread.
const QUEUED_CHANGES: usize = 1024;
const MAX_PARAMS: u32 = 20_000;

#[derive(Clone, Copy)]
struct Extensions {
    audio_ports: Option<PluginAudioPorts>,
    note_ports: Option<PluginNotePorts>,
    params: Option<PluginParams>,
    state: Option<PluginState>,
    presets: Option<PluginPresetLoad>,
}

/// What the plugin asks of Fader, from any thread; picked up by
/// [`Plugin::poll`].
#[derive(Default)]
pub(crate) struct Asked {
    extensions: OnceLock<Extensions>,
    callback: AtomicBool,
    restart: AtomicBool,
    changed: AtomicBool,
    values: AtomicBool,
}

impl<'a> SharedHandler<'a> for Asked {
    fn initializing(&self, plugin: InitializingPluginHandle<'a>) {
        let _ = self.extensions.set(Extensions {
            audio_ports: plugin.get_extension(),
            note_ports: plugin.get_extension(),
            params: plugin.get_extension(),
            state: plugin.get_extension(),
            presets: plugin.get_extension(),
        });
    }

    fn request_restart(&self) {
        self.restart.store(true, Ordering::Relaxed);
    }

    // Plugins are always processed, even when silent.
    fn request_process(&self) {}

    fn request_callback(&self) {
        self.callback.store(true, Ordering::Relaxed);
    }
}

impl HostParamsImplShared for Asked {
    fn request_flush(&self) {}
}

pub(crate) struct Main<'a>(&'a Asked);

impl<'a> MainThreadHandler<'a> for Main<'a> {}

impl HostStateImpl for Main<'_> {
    fn mark_dirty(&self) {
        self.0.changed.store(true, Ordering::Relaxed);
    }
}

impl HostParamsImplMainThread for Main<'_> {
    fn rescan(&self, _: ParamRescanFlags) {
        self.0.values.store(true, Ordering::Relaxed);
    }

    fn clear(&self, _: ClapId, _: ParamClearFlags) {}
}

impl HostPresetLoadImpl for Main<'_> {
    fn on_error(&self, _: Location, _: Option<&CStr>, _: i32, _: Option<&CStr>) {}

    fn loaded(&self, _: Location, _: Option<&CStr>) {
        self.0.values.store(true, Ordering::Relaxed);
        self.0.changed.store(true, Ordering::Relaxed);
    }
}

pub(crate) struct Host;

impl HostHandlers for Host {
    type Shared<'a> = Asked;
    type MainThread<'a> = Main<'a>;
    type AudioProcessor<'a> = ();

    fn declare_extensions(builder: &mut HostExtensions<Self>, _: &Self::Shared<'_>) {
        builder
            .register::<HostState>()
            .register::<HostParams>()
            .register::<HostPresetLoad>();
    }
}

/// One of a plugin's controls.
#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub id: u32,
    pub name: String,
    /// The part of the plugin it belongs to, such as `Filter 1`.
    pub group: String,
    pub min: f64,
    pub max: f64,
    pub default: f64,
    /// It moves in whole steps.
    pub stepped: bool,
    pub value: f64,
}

/// What a plugin has asked for since it was last polled.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct News {
    /// Its settings changed, so the project's copy is out of date.
    pub changed: bool,
    /// Its controls moved by themselves: read them again.
    pub values: bool,
    /// It wants to be stopped and started again.
    pub restart: bool,
}

/// A running plugin. Not `Send`: a plugin must be loaded, asked things and
/// shut down on one thread.
pub struct Plugin {
    instance: PluginInstance<Host>,
    id: String,
    extensions: Extensions,
    rate: u32,
    /// Control changes on their way to the audio half, while it runs.
    changes: Option<Producer<(ClapId, f64)>>,
}

impl Plugin {
    /// Loads a plugin found by a scan. Silent until [`Plugin::start`].
    pub fn load(found: &Found, rate: u32) -> Result<Self, String> {
        let entry = open(&found.file).map_err(|e| format!("{} {e}", found.name))?;
        let id = CString::new(found.id.as_str()).map_err(|e| e.to_string())?;
        let instance = PluginInstance::<Host>::new(
            |_| Asked::default(),
            |asked| Main(asked),
            &entry,
            &id,
            &host_info()?,
        )
        .map_err(|e| format!("{} would not start: {e}", found.name))?;
        let extensions = instance
            .access_shared_handler(|s| s.extensions.get().copied())
            .ok_or("the plugin did not start properly")?;
        Ok(Self {
            instance,
            id: found.id.clone(),
            extensions,
            rate,
            changes: None,
        })
    }

    /// Channels of each of the plugin's inputs or outputs.
    fn ports(&mut self, input: bool) -> Vec<usize> {
        let Some(ports) = self.extensions.audio_ports else {
            // Without a list of ports a plugin has one stereo output.
            return if input { Vec::new() } else { vec![2] };
        };
        let handle = self.instance.plugin_handle();
        (0..ports.count(&handle, input).min(64))
            .map(|index| {
                let mut info = AudioPortInfoBuffer::new();
                ports
                    .get(&handle, index, input, &mut info)
                    .map_or(2, |p| p.channel_count as usize)
            })
            .collect()
    }

    /// Whether it takes notes as MIDI too, which the wheels need.
    fn takes_midi(&mut self) -> bool {
        let Some(ports) = self.extensions.note_ports else {
            return false;
        };
        let handle = self.instance.plugin_handle();
        let mut info = NotePortInfoBuffer::new();
        ports
            .get(&handle, 0, true, &mut info)
            .is_some_and(|p| p.supported_dialects.supports(NoteDialect::Midi))
    }

    /// Gets the plugin ready to play; the engine is given the result.
    pub fn start(&mut self) -> Result<Box<dyn PluginNode>, String> {
        let (inputs, outputs) = (self.ports(true), self.ports(false));
        if outputs.first().is_none_or(|&channels| channels == 0) {
            return Err("this plugin makes no sound of its own".into());
        }
        let midi = self.takes_midi();
        let config = PluginAudioConfiguration {
            sample_rate: f64::from(self.rate),
            min_frames_count: 1,
            max_frames_count: MAX_PLUGIN_FRAMES as u32,
        };
        let stopped = self
            .instance
            .activate(|_, _| (), config)
            .map_err(|e| format!("the plugin would not start: {e}"))?;
        let processor = stopped
            .start_processing()
            .map_err(|_| "the plugin would not start playing")?;
        let (sender, receiver) = RingBuffer::new(QUEUED_CHANGES);
        self.changes = Some(sender);
        Ok(Box::new(Node::new(
            processor, &inputs, &outputs, midi, receiver,
        )))
    }

    /// Stops the plugin, given back the half that [`Plugin::start`] made.
    pub fn stop(&mut self, node: Box<dyn PluginNode>) {
        self.changes = None;
        let any: Box<dyn Any> = node.into_any();
        if let Ok(node) = any.downcast::<Node>() {
            if node.belongs_to(&self.instance) {
                self.instance.deactivate(node.into_stopped());
            }
        }
    }

    /// Does what the plugin has asked for. Call often, from its own thread.
    pub fn poll(&mut self) -> News {
        let (callback, news) = self.instance.access_shared_handler(|asked| {
            let take = |flag: &AtomicBool| flag.swap(false, Ordering::Relaxed);
            let news = News {
                changed: take(&asked.changed),
                values: take(&asked.values),
                restart: take(&asked.restart),
            };
            (take(&asked.callback), news)
        });
        if callback {
            self.instance.call_on_main_thread_callback();
        }
        news
    }

    /// Everything the plugin remembers, in its own format.
    pub fn save(&mut self) -> Result<Vec<u8>, String> {
        let state = self.extensions.state.ok_or("it cannot save its settings")?;
        let mut bytes = Vec::new();
        state
            .save(&self.instance.plugin_handle(), &mut bytes)
            .map_err(|e| e.to_string())?;
        Ok(bytes)
    }

    /// Puts back what [`Plugin::save`] gave.
    pub fn restore(&mut self, bytes: &[u8]) -> Result<(), String> {
        let state = self.extensions.state.ok_or("it cannot load its settings")?;
        state
            .load(&self.instance.plugin_handle(), &mut Cursor::new(bytes))
            .map_err(|e| e.to_string())
    }

    /// Switches to one of the plugin's ready-made sounds.
    pub fn load_sound(&mut self, sound: &Sound) -> Result<(), String> {
        let presets = self.extensions.presets.ok_or("it cannot load sounds")?;
        let c_string = |s: &str| CString::new(s).map_err(|e| e.to_string());
        let file = match &sound.file {
            Some(file) => Some(c_string(file.to_str().ok_or("its file name is not text")?)?),
            None => None,
        };
        let location = match &file {
            Some(path) => Location::File { path },
            None => Location::Plugin,
        };
        let key = sound.key.as_deref().map(c_string).transpose()?;
        presets
            .load_from_location(&self.instance.plugin_handle(), location, key.as_deref())
            .map_err(|e: PresetLoadError| format!("{}: {e}", sound.name))
    }

    /// The controls a person can move, with their values now.
    pub fn params(&mut self) -> Vec<Param> {
        let Some(params) = self.extensions.params else {
            return Vec::new();
        };
        let handle = self.instance.plugin_handle();
        let count = params.count(&handle).min(MAX_PARAMS);
        let mut buffer = ParamInfoBuffer::new();
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_string();
        let surge = self.id.starts_with("org.surge-synth-team.");
        let mut said = [0u8; 128];
        (0..count)
            .filter_map(|index| {
                let info = params.get_info(&handle, index, &mut buffer)?;
                let hidden = ParamInfoFlags::IS_HIDDEN | ParamInfoFlags::IS_READONLY;
                if info.flags.intersects(hidden) || info.max_value <= info.min_value {
                    return None;
                }
                let mut value = params
                    .get_value(&handle, info.id)
                    .unwrap_or(info.default_value);
                if surge && info.module == b"Macros" {
                    let words = params.value_to_text(&handle, info.id, value, &mut said);
                    value = surge_macro(value, words.ok().map(|w| text(w)).as_deref());
                }
                Some(Param {
                    id: info.id.get(),
                    name: text(info.name),
                    group: text(info.module).trim_matches('/').replace('/', " / "),
                    min: info.min_value,
                    max: info.max_value,
                    default: info.default_value,
                    stepped: info.flags.contains(ParamInfoFlags::IS_STEPPED),
                    value: value.clamp(info.min_value, info.max_value),
                })
            })
            .collect()
    }

    /// A control's value in the plugin's own words, such as `440 Hz`.
    pub fn param_text(&mut self, id: u32, value: f64) -> Option<String> {
        let params = self.extensions.params?;
        let mut buffer = [0u8; 128];
        let handle = self.instance.plugin_handle();
        let text = params
            .value_to_text(&handle, ClapId::from_raw(id)?, value, &mut buffer)
            .ok()?;
        Some(String::from_utf8_lossy(text).trim().to_string())
    }

    /// Moves a control. False if the plugin is not running or cannot keep up.
    pub fn set_param(&mut self, id: u32, value: f64) -> bool {
        match (&mut self.changes, ClapId::from_raw(id)) {
            (Some(changes), Some(id)) => changes.push((id, value)).is_ok(),
            _ => false,
        }
    }
}

/// Surge XT's macros are set from 0 to 1, as it says, but one that works
/// both ways reads back from -1 to 1. Its text is always right, if not as
/// exact, so it tells which of the two a value is.
fn surge_macro(value: f64, words: Option<&str>) -> f64 {
    let half = (value + 1.0) / 2.0;
    match words.and_then(|w| w.parse::<f64>().ok()) {
        Some(true_value) if (half - true_value).abs() < (value - true_value).abs() => half,
        _ => value,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_two_way_surge_macro_reads_on_the_scale_it_is_set_on() {
        assert!((surge_macro(-0.1811, Some("0.409449")) - 0.40945).abs() < 1e-4);
        assert_eq!(surge_macro(0.5, Some("0.749252")), 0.75);
        assert_eq!(surge_macro(0.5, Some("0.499252")), 0.5);
        assert_eq!(surge_macro(1.0, Some("0.999252")), 1.0);
        assert_eq!(surge_macro(0.3, None), 0.3);
    }
}
