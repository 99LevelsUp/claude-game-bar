//! The claude-game-bar library: everything the binary's modes are built from, shared by the
//! binary, the integration tests and the developer tooling (`xtask`).

pub mod bar;
pub mod cli;
pub mod env;
mod files;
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
mod skin_images;
pub mod skin_package;
pub mod skins;
pub mod thread_clock;
pub mod tool;
pub mod vars_store;
pub mod vars_sync;
#[cfg(windows)]
mod win;

/// The version this binary was built as.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The time now in milliseconds since the Unix epoch.
pub fn now_ms() -> i64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}
