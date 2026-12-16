//! How the bridge starts a daemon: through a short-lived copy of itself.
//!
//! Claude Code ends a mod's child by closing its stdin and then killing the child and its whole
//! process tree within a few seconds. A daemon the bridge started itself would be in that tree
//! and die with it. So the bridge starts `claude-game-bar mod-bridge-start`, the intermediate,
//! which starts the daemon detached ([`spawn::spawn_orphan`]) and exits at once: the daemon is
//! then an orphan whose parent is gone, outside the tree the kill walks.
//!
//! On Windows the daemon also breaks away from the bridge's job where the job allows it, and keeps
//! a handle to the dead intermediate, so the intermediate's process id is not reused while the
//! daemon runs and the daemon's parent id never comes to name a process in the bridge's tree. On
//! Unix the daemon starts in a session of its own and is reparented when the intermediate exits.
//!
//! The daemon started is the current version of the install: the version folder the install
//! record names as current when the bridge runs from another folder of the same install, else the
//! bridge's own binary. Starts are throttled by the install's claim file, one per
//! [`START_THROTTLE`] for every bridge together.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;

use crate::identity::{self, BIN_DIR, Placed};
use crate::install::Record;
use crate::install::folders::fold;
use crate::install::record::is_folder_name;
use crate::{ipc, probe, spawn};

/// The hidden mode of the intermediate.
pub const INTERMEDIATE_MODE: &str = "mod-bridge-start";

/// One daemon start per this window, for every bridge of an install together.
pub const START_THROTTLE: Duration = Duration::from_secs(15);

/// `GAMEBAR_BRIDGE_START=1`: an inert bridge still starts its daemon. The bridge's own tests set it
/// next to `GAMEBAR_INERT=1`, each in a runtime directory of its own; nothing else does.
pub const START_WHEN_INERT: &str = "GAMEBAR_BRIDGE_START";

/// Whether this bridge may start a daemon: not when inert (`GAMEBAR_INERT=1`), which starts nothing
/// detached, unless [`START_WHEN_INERT`] asks for it.
pub fn may_start() -> bool {
    !crate::env::inert() || std::env::var(START_WHEN_INERT).as_deref() == Ok("1")
}

/// Starts a daemon for the install `id` in `dir` through the intermediate, when the bridge may
/// start one and the start claim allows it. True when the intermediate was started. Never waits
/// for it: a thread does.
pub fn start_daemon(dir: &Path, id: &str) -> io::Result<bool> {
    if !may_start() {
        return Ok(false);
    }
    ipc::ensure_runtime_dir(dir)?;
    if !spawn::claim_start(&probe::claim_file(dir, id), spawn::now_ms(), START_THROTTLE)? {
        return Ok(false);
    }
    let me = std::env::current_exe()?;
    let mut cmd = Command::new(&me);
    cmd.arg(INTERMEDIATE_MODE)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(folder) = me.parent() {
        cmd.current_dir(folder);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn()?;
    // Waited for, so it leaves no zombie behind on Unix.
    let _ = std::thread::Builder::new()
        .name("gamebar-start".into())
        .spawn(move || child.wait());
    Ok(true)
}

/// `claude-game-bar mod-bridge-start`: starts the daemon and exits.
pub fn run_intermediate() -> ExitCode {
    let Ok(exe) = daemon_exe() else {
        return ExitCode::FAILURE;
    };
    let folder = exe
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    match spawn::spawn_orphan(&exe, &["daemon"], &folder) {
        Ok(_) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

/// The binary of the install's current version.
pub fn daemon_exe() -> io::Result<PathBuf> {
    let own = std::env::current_exe()?;
    let current = identity::current()
        .placed
        .and_then(|p| current_folder(&p, &own));
    Ok(current.unwrap_or(own))
}

/// The binary of the version folder the install record of `placed` names as current, when that
/// is another folder than `placed`'s and holds a binary named as `own`.
pub fn current_folder(placed: &Placed, own: &Path) -> Option<PathBuf> {
    let current = Record::try_read(&placed.install_dir).ok()?.current?;
    if fold(&current) == fold(&placed.folder) || !is_folder_name(&current) {
        return None;
    }
    let exe = placed
        .install_dir
        .join(BIN_DIR)
        .join(&current)
        .join(own.file_name()?);
    exe.is_file().then_some(exe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_record_names_the_binary_to_start() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("install");
        let exe_name = if cfg!(windows) { "x.exe" } else { "x" };
        for folder in ["v1", "v2"] {
            let bin = dir.join(BIN_DIR).join(folder);
            std::fs::create_dir_all(&bin).unwrap();
            std::fs::write(bin.join(exe_name), "").unwrap();
        }
        let placed = Placed {
            install_dir: dir.clone(),
            folder: "v1".into(),
        };
        let own = dir.join(BIN_DIR).join("v1").join(exe_name);
        let write = |current: &str| {
            Record {
                current: Some(current.into()),
                ..Record::default()
            }
            .write(&dir)
            .unwrap();
        };
        assert_eq!(current_folder(&placed, &own), None, "no record");
        write("v1");
        assert_eq!(
            current_folder(&placed, &own),
            None,
            "this folder is current"
        );
        write("v2");
        assert_eq!(
            current_folder(&placed, &own),
            Some(dir.join(BIN_DIR).join("v2").join(exe_name))
        );
        write("v3");
        assert_eq!(current_folder(&placed, &own), None, "no binary there");
        write("..");
        assert_eq!(current_folder(&placed, &own), None, "not a folder name");
    }
}
