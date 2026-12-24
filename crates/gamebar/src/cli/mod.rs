//! The commands that a user runs by hand: `install`, which the install script calls, and
//! `uninstall`.

pub mod claude;
mod install;
mod uninstall;

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use gamebar_core::dirs::{runtime_dir, user_dir};

pub use install::install;
pub use uninstall::uninstall;

use crate::host::LiveHost;
use crate::identity;
use crate::install::verify::{Key, OWNER};

/// How long another process may hold the install.
const LOCKED: Duration = Duration::from_secs(10);

/// What the two commands work with.
pub struct Setup {
    pub user_dir: PathBuf,
    pub install_dir: PathBuf,
    pub runtime_dir: PathBuf,
    /// This program's file.
    pub exe: PathBuf,
    /// Where Claude Code is looked for: the value of `PATH`.
    pub path: OsString,
    /// The key that releases are signed with.
    pub key: Option<Key>,
}

impl Setup {
    fn from_process() -> Setup {
        let mut host = LiveHost::new(Arc::new(crate::host::process_env()), HashMap::new());
        let exe = identity::current_exe();
        let runtime_dir = runtime_dir(&mut host).into();
        // One that was installed belongs to the install it is in, whatever the environment says.
        let (user_dir, install_dir) = match identity::of_exe(&exe).placed {
            Some(placed) => {
                let user_dir = placed.install_dir.ancestors().nth(2);
                let user_dir = user_dir.map(PathBuf::from).unwrap_or_default();
                (user_dir, placed.install_dir)
            }
            None => {
                let dir = PathBuf::from(user_dir(&mut host));
                let dir = std::path::absolute(&dir).unwrap_or(dir);
                let install_dir = install_dir(&dir);
                (dir, install_dir)
            }
        };
        Setup {
            user_dir,
            install_dir,
            runtime_dir,
            exe,
            path: std::env::var_os("PATH").unwrap_or_default(),
            key: OWNER,
        }
    }
}

/// The directory of the one install that the user directory `user_dir` has. It depends on nothing
/// else: the install script runs the binary from another folder every time.
pub fn install_dir(user_dir: &std::path::Path) -> PathBuf {
    identity::install_dir(user_dir, &identity::install_id(user_dir))
}

/// Runs `command`; it answers whether all of it was done, or why nothing was.
pub fn run(command: impl FnOnce(&Setup, &mut dyn Write) -> Result<bool, String>) -> ExitCode {
    match command(&Setup::from_process(), &mut std::io::stdout()) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(why) => {
            eprintln!("claude-game-bar: {why}");
            ExitCode::FAILURE
        }
    }
}

/// A line for the user; one that nobody can read any more changes nothing.
fn say(out: &mut dyn Write, line: &str) {
    let _ = writeln!(out, "{line}").and_then(|()| out.flush());
}
