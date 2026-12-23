//! Loads other people's instruments into Fader. They are CLAP plugins, an
//! open format with native Linux plugins such as Surge XT.
//!
//! [`scan`] finds what is installed, in a process of its own so that a
//! broken plugin cannot take Fader down with it. [`Plugin`] is one running
//! copy: it stays on the interface's thread and hands the engine a
//! [`fader_engine::PluginNode`] that makes the sound.

mod host;
mod node;
pub mod scan;

pub use host::{News, Param, Plugin};
pub use scan::{Found, Sound};
