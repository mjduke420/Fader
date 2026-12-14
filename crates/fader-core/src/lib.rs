//! Fader's project model: channels, patterns, playlist and mixer.
//! Pure data and logic; no audio or UI code lives here.

pub mod automation;
pub mod dynamics;
pub mod groove;
pub mod library;
pub mod live_set;
pub mod model;
pub mod note_edit;
pub mod project;

pub use automation::*;
pub use dynamics::{DuckFx, LimiterFx};
pub use model::*;
