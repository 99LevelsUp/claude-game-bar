//! The claude-game-bar library: everything the binary's modes are built from, shared by the
//! binary, the integration tests and the developer tooling (`xtask`).

pub mod assets;
pub mod bridge;
pub mod daemon;
pub mod env;
pub mod host;
pub mod identity;
pub mod install;
pub mod ipc;
pub mod probe;
pub mod reap;
pub mod spawn;
#[cfg(windows)]
mod win;

/// The version this binary was built as.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
