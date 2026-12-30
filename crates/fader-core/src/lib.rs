//! Fader's project model: channels, patterns, playlist and mixer.
//! Pure data and logic; no audio or UI code lives here.

pub mod arp;
pub mod audio_clip;
pub mod audio_edit;
pub mod automation;
pub mod dynamics;
pub mod groove;
pub mod guitar;
pub mod harmony;
pub mod library;
pub mod live_set;
pub mod model;
pub mod modulation;
pub mod note_edit;
pub mod params;
pub mod plugin;
pub mod presets;
pub mod project;
pub mod singing;

pub use arp::{Arp, ArpMode};
pub use audio_clip::{stretch_for, AudioClip};
pub use automation::*;
pub use dynamics::{DuckFx, LimiterFx, OttFx, SaturatorFx, SaturatorKind};
pub use guitar::GuitarSettings;
pub use harmony::{ChordKind, SongKey};
pub use model::*;
pub use modulation::*;
pub use params::{BassParam, FxParam, SamplerParam, SynthParam};
pub use plugin::{PluginParams, PluginState};
pub use singing::{Scale, TuneFx, VocoderFx, VoiceSettings};
