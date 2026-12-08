//! The render core of claude-game-bar.
//!
//! Given a snapshot of everything a render reads from outside (payload, environment,
//! clock, journal, state files, assets), the core returns the frame bytes and the state
//! writes. It performs no I/O of its own: every read and write goes through a [`host::Host`],
//! so recorded 3.x inputs can be replayed exactly.

pub mod ansi;
pub mod assets;
pub mod chat;
pub mod dirs;
pub mod games;
pub mod host;
pub mod js;
pub mod layout;
pub mod metrics;
pub mod nodes;
pub mod path;
pub mod raster;
pub mod render;
pub mod replay;
pub mod script;
pub mod select;
pub mod skin;
pub mod skin_assets;
pub mod text;
pub mod theme;
pub mod warning;
