//! Version folders: named for the binary they hold, created owner-only, never overwritten, kept
//! while anything may still run them.
//!
//! A folder is named `<version>-<10 hex digits of SHA-256 over the binary>`, so a rebuilt binary
//! of the same version gets a folder of its own. Every tick and hook refreshes a last-used stamp
//! in the folder it runs from; a folder is removed only when nothing in the install's record names
//! it and its stamp is older than [`RETIRE_AFTER`].

use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io;
use std::path::Path;
use std::time::{Duration, SystemTime};

use sha2::{Digest, Sha256};

use super::lock::InstallLock;
use super::private_dir::check_owner_only;
use crate::identity::BIN_DIR;

/// The stamp file inside a version folder; its modification time is the folder's last use.
pub const STAMP_FILE: &str = "last-used";

/// A stamp younger than this is left alone, so most runs pay one `stat` and no write.
pub const STAMP_REFRESH: Duration = Duration::from_secs(6 * 60 * 60);

/// A folder nothing names and nothing has run for this long is removed.
pub const RETIRE_AFTER: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// The folder name for `binary` of `version`.
pub fn folder_name(version: &str, binary: &[u8]) -> String {
    let mut hash = gamebar_core::js::hex_lower(&Sha256::digest(binary));
    hash.truncate(10);
    format!("{version}-{hash}")
}

/// The version of a folder named by [`folder_name`]; None for any other name.
pub fn version_of(folder: &str) -> Option<&str> {
    let (version, hash) = folder.rsplit_once('-')?;
    let hex = hash.len() == 10
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b.to_ascii_lowercase()));
    (hex && !version.is_empty()).then_some(version)
}

/// Refreshes the folder's last-used stamp when it is missing or older than [`STAMP_REFRESH`];
/// true when it wrote.
pub fn touch_stamp(folder: &Path, now: SystemTime) -> io::Result<bool> {
    let stamp = folder.join(STAMP_FILE);
    if let Ok(t) = fs::metadata(&stamp).and_then(|m| m.modified())
        && now
            .duration_since(t)
            .map_or(true, |age| age < STAMP_REFRESH)
    {
        return Ok(false);
    }
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&stamp)?;
    file.set_modified(now)?;
    Ok(true)
}

/// One spelling of a folder name for comparing: Windows file names ignore case.
pub fn fold(name: &str) -> String {
    if cfg!(windows) {
        name.to_lowercase()
    } else {
        name.to_string()
    }
}

/// Removes the version folders of the install `lock` guards that `keep` does not name (folded
/// with [`fold`]) and that nothing has used for [`RETIRE_AFTER`] at `now`. Taking the held lock
/// means a switch cannot name a folder between the reading of `keep` and the removal; `keep` must
/// be read under that same lock. Refuses an install or `bin` folder that is a link or that
/// others may change, looks only inside `bin` and never follows a link out of it. Returns the
/// removed names; a folder that cannot be removed (a binary in it still runs) stays for the
/// next pass.
pub fn collect_garbage(
    lock: &InstallLock,
    keep: &HashSet<String>,
    now: SystemTime,
) -> io::Result<Vec<String>> {
    let install_dir = lock.install_dir();
    let bin = install_dir.join(BIN_DIR);
    check_owner_only(install_dir)?;
    check_owner_only(&bin)?;
    let mut removed = Vec::new();
    for entry in fs::read_dir(&bin)? {
        let entry = entry?;
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if keep.contains(&fold(&name)) || !entry.file_type()?.is_dir() {
            continue;
        }
        let path = entry.path();
        let last_used = fs::metadata(path.join(STAMP_FILE))
            .and_then(|m| m.modified())
            .or_else(|_| entry.metadata().and_then(|m| m.modified()));
        let Ok(last_used) = last_used else {
            continue;
        };
        if now
            .duration_since(last_used)
            .is_ok_and(|age| age > RETIRE_AFTER)
            && fs::remove_dir_all(&path).is_ok()
        {
            removed.push(name);
        }
    }
    Ok(removed)
}
