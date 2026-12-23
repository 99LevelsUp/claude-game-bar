//! The claude-game-bar library: everything the binary's modes are built from, shared by the
//! binary, the integration tests and the developer tooling (`xtask`).

pub mod assets;
pub mod bar;
pub mod env;
pub mod fsx;
pub mod host;
pub mod identity;
pub mod install;
pub mod lease;
pub mod lock;
#[cfg(windows)]
pub mod owner;
pub mod procs;
pub mod rates_writer;
pub mod runtime_dir;
pub mod settings;
pub mod skin_package;
pub mod skins;
pub mod tool;
pub mod vars_store;
pub mod vars_sync;
#[cfg(windows)]
mod win;

/// The version this binary was built as.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
