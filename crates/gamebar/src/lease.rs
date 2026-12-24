//! Measurements sessions share: one session's process measures, the others read its result.
//!
//! A measurement has one file in the runtime directory. It is read without a lock. Whoever finds
//! the reading due takes the lock on `<file>.lock` without waiting, measures, and writes the file
//! atomically; whoever finds the lock held goes on with the last reading. The operating system
//! releases the lock of a process that dies.
//!
//! Each session judges by its own frequency whether a reading is due, so a measurement runs as
//! often as the session that wants it most often asks, and slows down once that session ends.
//!
//! A file is written anew at least once in the longest frequency there is, an hour, while any
//! session wants it. So one not written for a day is read by nobody, and [`sweep`] removes it.
//!
//! That is so in the runtime directory. The daily look for updates of skins
//! ([`crate::skins::update`]) has its file in the skins folder, which [`sweep`] does not touch.
//!
//! The name holds the version of the layout, so bars of two versions measure apart and neither
//! overwrites what it cannot read.

use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

use gamebar_core::json::{num, parse, stringify};

use crate::lock::FileLock;

/// The file of every measurement in the runtime directory starts with this.
pub const PREFIX: &str = "gamebar_shared_";

/// The layout of the file; one of another version counts as missing.
const VERSION: u64 = 1;

/// A longer file is not one of these.
const MAX_FILE: u64 = 64 * 1024;

/// A file not written for this long is removed.
const KEPT: Duration = Duration::from_secs(24 * 3600);

/// What a measurement last gave.
#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    /// When the value was measured, in seconds since the epoch; 0 when it never was.
    pub at: f64,
    pub value: Value,
    /// When it was last measured, successfully or not.
    pub tried: f64,
    /// The failed measurements since the value.
    pub failures: u32,
    /// The seconds between two measurements: in the file those the last measurer asked for.
    pub every: f64,
}

/// How one measurement ended.
#[derive(Debug)]
pub enum Measured {
    /// Null when there is nothing to measure.
    Value(Value),
    Failed,
    /// The process is ending.
    Stopped,
}

/// What [`take`] came back with.
#[derive(Debug, PartialEq)]
pub enum Taken {
    /// A reading that is not due, measured here or by another session.
    Reading(Reading),
    /// Another session is measuring; the last reading, if there is one.
    Busy(Option<Reading>),
    Stopped,
}

/// The file of the measurement `name` in the runtime directory `dir`.
pub fn file(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{PREFIX}{name}.v{VERSION}.json"))
}

/// The reading in `file`, None when there is none.
pub fn read(file: &Path) -> Option<Reading> {
    let mut text = String::new();
    let open = File::open(file).ok()?;
    open.take(MAX_FILE).read_to_string(&mut text).ok()?;
    let v = parse(&text)?;
    if v["v"].as_u64() != Some(VERSION) {
        return None;
    }
    Some(Reading {
        at: v["at"].as_f64()?,
        value: v["value"].clone(),
        tried: v["tried"].as_f64()?,
        failures: u32::try_from(v["failures"].as_u64()?).ok()?,
        every: v["every"].as_f64()?,
    })
}

pub(crate) fn lock_of(file: &Path) -> PathBuf {
    let mut lock = file.as_os_str().to_owned();
    lock.push(".lock");
    lock.into()
}

fn write(file: &Path, r: &Reading) -> io::Result<()> {
    let v = json!({
        "v": VERSION,
        "at": num(r.at),
        "value": r.value,
        "tried": num(r.tried),
        "failures": r.failures,
        "every": num(r.every),
    });
    crate::files::write_atomic(file, &stringify(&v))
}

/// A reading that is not `due`: the one in `file`, or a new one by `measure`, asked for every
/// `every` seconds. `own` is the last one this process has: it counts where it is the newer one, so
/// a file that cannot be written loses nothing. Without a `file` nothing is shared, and where its
/// lock cannot be had nothing is written.
pub fn take(
    file: Option<&Path>,
    own: Option<&Reading>,
    every: f64,
    now: impl Fn() -> f64,
    due: impl Fn(&Reading) -> bool,
    measure: impl FnOnce() -> Measured,
) -> Taken {
    let last = || {
        let shared = file.and_then(read);
        // One from after now was made before the clock was set back: it is not the newer one.
        let is_newer = |own: &&Reading| {
            let newer_than = |s: &Reading| own.tried > s.tried && own.tried <= now();
            shared.as_ref().is_none_or(newer_than)
        };
        own.filter(is_newer).cloned().or(shared)
    };
    if let Some(r) = last().filter(|r| !due(r)) {
        return Taken::Reading(r);
    }
    let shared = match file {
        None => None,
        Some(f) => match FileLock::acquire(&lock_of(f), Duration::ZERO) {
            Ok(lock) => Some((f, lock)),
            Err(e) if e.kind() == io::ErrorKind::TimedOut => return Taken::Busy(last()),
            Err(_) => None,
        },
    };
    // Another session may have measured between the read and the lock.
    let last = last();
    if let Some(r) = last.as_ref().filter(|r| !due(r)) {
        return Taken::Reading(r.clone());
    }
    let tried = now();
    let reading = match measure() {
        Measured::Stopped => return Taken::Stopped,
        Measured::Value(value) => Reading {
            at: tried,
            value,
            tried,
            failures: 0,
            every,
        },
        Measured::Failed => {
            let (at, value, failures) =
                last.map_or((0.0, Value::Null, 0), |r| (r.at, r.value, r.failures));
            Reading {
                at,
                value,
                tried,
                failures: failures.saturating_add(1),
                every,
            }
        }
    };
    if let Some((f, _lock)) = &shared {
        // One that cannot be written is still this session's.
        let _ = write(f, &reading);
    }
    Taken::Reading(reading)
}

/// Removes the measurements in `dir` nobody has written for a day, with their locks and what a
/// killed writer left. A measurement goes under its own lock, so never one being made or just
/// written. A session that had opened the lock before it went and takes it after holds a lock
/// nobody else sees: that costs at most one measurement made twice.
pub fn sweep(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for name in entries.filter_map(|e| e.ok()?.file_name().into_string().ok()) {
        let path = dir.join(&name);
        if !name.starts_with(PREFIX) || !is_old(&path) {
            continue;
        }
        let file = match name.strip_suffix(".lock") {
            // Opened, never written: a lock goes with its measurement.
            Some(guarded) if dir.join(guarded).exists() => continue,
            Some(guarded) => dir.join(guarded),
            None => path.clone(),
        };
        let lock = lock_of(&file);
        let Ok(_held) = FileLock::acquire(&lock, Duration::ZERO) else {
            continue;
        };
        if is_old(&path) {
            let _ = std::fs::remove_file(&path);
        }
        if !file.exists() {
            let _ = std::fs::remove_file(&lock);
        }
    }
}

fn is_old(path: &Path) -> bool {
    let written = std::fs::metadata(path).and_then(|m| m.modified());
    written.is_ok_and(|at| {
        SystemTime::now()
            .duration_since(at)
            .is_ok_and(|age| age > KEPT)
    })
}
