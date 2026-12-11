//! Fader's realtime audio engine: sequencer, sampler and synth voices, and
//! the mixer. `Engine::process` never allocates, locks or does I/O, so it is
//! safe to call from an audio callback.

pub mod chop;
mod engine;
mod fx;
pub mod kit;
mod sample;
mod voice;

pub use engine::{
    midi_note_target, render_offline, Command, DeckMix, Engine, EngineHandle, Garbage, LiveState,
    Queued, Shared, Snapshot,
};
pub use fx::{eq_response_db, FxState};
pub use sample::{write_flac, write_wav, Sample};
