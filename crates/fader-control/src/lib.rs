//! Remote control of a running Fader, used by the MCP server so an AI
//! assistant can build beats and change settings while you watch.

pub mod client;
mod describe;
pub mod edit;
pub mod protocol;
pub mod server;

pub use edit::{apply, sampler_channel, Outcome, Transport};
pub use protocol::{NewInstrument, NoteSpec, Op, Request, Response};
