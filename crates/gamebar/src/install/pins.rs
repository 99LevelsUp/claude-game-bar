//! Which version folders are in use, and when a bar last started from each.
//!
//! Every bar that runs from a version folder holds a lock on a file of its own in the folder's
//! `pins`, for as long as it runs. The file's time is when that bar started. The lock ends with the
//! process however it ends, so a bar that was killed keeps nothing in use.

use std::fs::{self, File};
use std::io;
use std::path::Path;
use std::time::{Duration, SystemTime};

use super::private_dir::ensure_owner_only;
use crate::lock::FileLock;

const PINS: &str = "pins";
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// Keeps a version folder in use until it is dropped.
#[derive(Debug)]
pub struct Pin {
    _lock: FileLock,
}

impl Pin {
    /// Says that this process runs from `folder`, from now on.
    pub fn take(folder: &Path) -> io::Result<Pin> {
        let dir = folder.join(PINS);
        ensure_owner_only(&dir)?;
        let path = dir.join(format!("{}.lock", std::process::id()));
        let lock = FileLock::acquire(&path, Duration::ZERO)?;
        // A file of an earlier process with this id has that one's time.
        let file = File::options().write(true).open(&path)?;
        file.set_modified(SystemTime::now())?;
        Ok(Pin { _lock: lock })
    }
}

/// When a bar last started from `folder`, or `placed` when that is later; None while one runs. What
/// cannot be told counts as in use. Files of ended bars that started more than a day ago are deleted,
/// but for the newest.
pub fn last_use(folder: &Path, placed: SystemTime) -> Option<SystemTime> {
    let entries = match fs::read_dir(folder.join(PINS)) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Some(placed),
        Err(_) => return None,
    };
    let mut ended = Vec::new();
    let mut is_used = false;
    for entry in entries {
        let path = entry.ok()?.path();
        // Asked before the lock is tried, as that would make a file that is gone meanwhile.
        let Ok(at) = fs::metadata(&path).and_then(|m| m.modified()) else {
            continue;
        };
        match FileLock::acquire(&path, Duration::ZERO) {
            Ok(_) => ended.push((at, path)),
            Err(_) => is_used = true,
        }
    }
    ended.sort();
    let newest = ended.pop().map_or(placed, |(at, _)| at.max(placed));
    for (at, path) in ended {
        if at.elapsed().is_ok_and(|age| age > DAY) {
            let _ = fs::remove_file(path);
        }
    }
    (!is_used).then_some(newest)
}
