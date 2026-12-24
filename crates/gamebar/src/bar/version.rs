//! Which binary draws a session: the one of the version the mod wants.
//!
//! The mod names its version in `hello`. A process of that version draws. A process of another
//! version looks for the wanted one among its install's version folders: the record's current
//! folder first, then the previous one, then any other of that version. When it is there, the
//! process answers `restart` with that folder's binary and ends, and the mod starts that binary.
//! When it is not, the process draws anyway with a notice that it is behind, has the version
//! downloaded ([`fetch_bin`](crate::install::fetch_bin)) and looks again about once a minute until it
//! appears.
//!
//! Only a binary that is verified in a folder of an owner-only install counts as installed.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::identity::{BIN_DIR, Placed};
use crate::install::check_owner_only;
use crate::install::folders::{fold, version_of};
use crate::install::record::Record;
use crate::install::verify::{Key, verified};

/// How often a process that is behind looks for the wanted version again.
pub const RECHECK: Duration = Duration::from_secs(60);

/// Where the wanted version stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wanted {
    /// It is this binary's own.
    Own,
    /// It is installed: its binary.
    Installed(PathBuf),
    /// It is not installed.
    Missing,
}

/// Where version `wanted` stands for a binary of version `own` placed at `placed`. Only one signed by
/// the holder of `key` is installed.
pub fn look_up(wanted: &str, own: &str, placed: Option<&Placed>, key: Option<&Key>) -> Wanted {
    if wanted == own {
        return Wanted::Own;
    }
    placed
        .and_then(|p| installed(&p.install_dir, wanted, key))
        .map_or(Wanted::Missing, Wanted::Installed)
}

/// The binary of version `wanted` in the install at `install_dir`, when an owner-only folder of
/// that version holds one that is verified.
pub fn installed(install_dir: &Path, wanted: &str, key: Option<&Key>) -> Option<PathBuf> {
    let bin = install_dir.join(BIN_DIR);
    if check_owner_only(install_dir).is_err() || check_owner_only(&bin).is_err() {
        return None;
    }
    let record = Record::read(install_dir);
    let mut folders: Vec<String> = std::fs::read_dir(&bin)
        .ok()?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|name| version_of(name) == Some(wanted))
        .collect();
    folders.sort();
    let rank = |name: &String| {
        let named = |f: &Option<String>| f.as_deref().is_some_and(|f| fold(f) == fold(name));
        if named(&record.current) {
            0
        } else if named(&record.previous) {
            1
        } else {
            2
        }
    };
    folders.sort_by_key(rank);
    folders.into_iter().find_map(|name| {
        let folder = bin.join(&name);
        let exe = folder.join(binary_name());
        let is_right = |r: &str| r == wanted;
        let is_verified = || verified(&exe, key).is_ok_and(|r| is_right(&r.version));
        (check_owner_only(&folder).is_ok() && is_verified()).then_some(exe)
    })
}

/// The binary's file name in a version folder.
pub fn binary_name() -> String {
    format!("claude-game-bar{}", std::env::consts::EXE_SUFFIX)
}
