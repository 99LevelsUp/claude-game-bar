//! The claude-game-bar binary's modules, as a library so the binary, the integration tests and
//! the developer tooling (`xtask`) share one implementation.

pub mod ipc;
pub mod probe;
pub mod reap;
pub mod spawn;
