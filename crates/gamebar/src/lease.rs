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

use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

use gamebar_core::json::{num, parse, stringify};

use crate::lock::FileLock;

/// Every shared measurement's file starts with this.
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
    /// The seconds between two measurements the last measurer asked for.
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
    dir.join(format!("{PREFIX}{name}.json"))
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

fn write(file: &Path, r: &Reading) -> io::Result<()> {
    let v = json!({
        "v": VERSION,
        "at": num(r.at),
        "value": r.value,
        "tried": num(r.tried),
        "failures": r.failures,
        "every": num(r.every),
    });
    crate::assets::write_atomic(file, &stringify(&v))
}

/// A reading that is not `due`: the one in `file`, or a new one by `measure`, asked for every
/// `every` seconds. Without a `file`, when there is no directory to share through, the reading is
/// this process's own and `own` the last one.
pub fn take(
    file: Option<&Path>,
    own: Option<&Reading>,
    every: f64,
    now: impl Fn() -> f64,
    due: impl Fn(&Reading) -> bool,
    measure: impl FnOnce() -> Measured,
) -> Taken {
    let last = || file.map_or_else(|| own.cloned(), read);
    if let Some(r) = last().filter(|r| !due(r)) {
        return Taken::Reading(r);
    }
    let _lock = match file {
        None => None,
        Some(f) => {
            let mut lock = f.as_os_str().to_owned();
            lock.push(".lock");
            match FileLock::acquire(Path::new(&lock), Duration::ZERO) {
                Ok(lock) => Some(lock),
                Err(_) => return Taken::Busy(last()),
            }
        }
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
    if let Some(f) = file {
        // One that cannot be written is still this session's.
        let _ = write(f, &reading);
    }
    Taken::Reading(reading)
}

/// Removes the measurements in `dir` nobody has written for a day, with their locks and what a
/// killed writer left. A lock removed while a session takes it costs at most one measurement made
/// twice.
pub fn sweep(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let is_old = |path: &Path| {
        let written = std::fs::metadata(path).and_then(|m| m.modified()).ok()?;
        Some(
            SystemTime::now()
                .duration_since(written)
                .is_ok_and(|age| age > KEPT),
        )
    };
    let old: Vec<PathBuf> = entries
        .filter_map(|e| {
            let name = e.ok()?.file_name().into_string().ok()?;
            let path = name.starts_with(PREFIX).then(|| dir.join(&name))?;
            // A lock is as old as the measurement it guards.
            let guarded = name.strip_suffix(".lock").map(|n| dir.join(n));
            let age_of = guarded.filter(|g| g.exists());
            is_old(age_of.as_ref().unwrap_or(&path))?.then_some(path)
        })
        .collect();
    for path in old {
        let _ = std::fs::remove_file(path);
    }
}
