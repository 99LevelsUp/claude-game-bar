//! The core of claude-game-bar.
//!
//! The core turns what a render reads from outside (payload, environment, clock, journal, state
//! files) into the session's metric values and state writes, and images into glyphs. It performs
//! no I/O of its own: every read and write goes through a [`host::Host`], so recorded inputs can
//! be replayed exactly.

pub mod ansi;
pub mod cells;
pub mod contract;
pub mod dirs;
pub mod glyph_sets;
pub mod host;
pub mod json;
pub mod layout;
pub mod lua;
pub mod metrics;
pub mod paths;
pub mod raster;
pub mod render_timing;
pub mod replay;
pub mod skin_manifest;
pub mod text;
