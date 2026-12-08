//! The render core of claude-game-bar.
//!
//! Given a snapshot of everything a render reads from outside (payload, environment,
//! clock, journal, state files, assets), the core returns the frame bytes and the state
//! writes. It performs no I/O of its own: every read and write goes through a [`host::Host`],
//! so recorded 3.x inputs can be replayed exactly.

pub mod ansi;
pub mod assets;
pub mod dirs;
pub mod host;
pub mod js;
pub mod metrics;
pub mod path;
pub mod raster;
pub mod render;
pub mod replay;
pub mod text;
pub mod warning;
