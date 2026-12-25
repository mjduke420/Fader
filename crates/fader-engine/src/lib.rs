//! Fader's realtime audio engine: sequencer, sampler and synth voices, and
//! the mixer. `Engine::process` never allocates, locks or does I/O, so it is
//! safe to call from an audio callback.

pub mod chop;
mod engine;
mod fx;
pub mod kit;
mod sample;
mod singing;
mod stretch;
mod svf;
mod voice;

pub use engine::{
    midi_note_is_pad, midi_note_target, render_offline, render_with_plugins, Command, DeckMix,
    Engine, EngineHandle, Garbage, LiveState, PluginEvent, PluginEventKind, PluginNode, PluginSlot,
    Queued, Shared, Snapshot, MAX_PLUGIN_FRAMES,
};
pub use fx::{eq_response_db, FxState};
pub use sample::{write_flac, write_wav, Sample};
pub use singing::{MicFeed, TakeProgress, TakeState, VoiceState, VoiceTake};
