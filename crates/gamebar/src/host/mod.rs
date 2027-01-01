//! The host over the real machine: the [`Host`] a render reads from and writes to when it draws a
//! live session.
//!
//! A [`LiveHost`] is made for one render (or one session's renders) and holds:
//! - the session's environment: a base (normally this process's environment, [`process_env`])
//!   with the session's forwarded variables over it. A name in [`FORWARDED_ENV`] the session
//!   leaves unset is unset for the render, whatever the base says;
//! - the path rules of the platform it runs on, resolving from the process's directory;
//! - the writer of the account's shared rate file ([`RatesWriter`]), lent by the caller, which
//!   keeps it for the life of the process.
//!
//! Files are read and written with `std::fs`; a write goes through a temporary file, so a reader
//! never sees it half written. The live reads are answered from the operating system
//! ([`machine`]) and the clock.

pub mod machine;

use std::cell::Cell;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gamebar_core::host::{DirEntry, FileStat, FsError, Host, SharedUpdate};
use gamebar_core::json::num;
use gamebar_core::paths::{Paths, Platform};
use serde_json::{Value, json};

use crate::rates_writer::RatesWriter;

/// The per-session settings: the variables the mod forwards from the session's environment. Every
/// other setting is the process's own.
pub const FORWARDED_ENV: &[&str] = &[
    "GAMEBAR_SKIN",
    "GAMEBAR_MAX_ROWS",
    "GAMEBAR_GLYPHS",
    "GAMEBAR_JOINED_EMOJI",
    "TERM",
    "TERM_PROGRAM",
    "TMUX",
    "VTE_VERSION",
    "WT_SESSION",
    "SSH_CONNECTION",
    "SSH_TTY",
    "CLAUDE_CONFIG_DIR",
    "CLAUDE_CODE_TASK_LIST_ID",
    "CLAUDE_CODE_EFFORT_LEVEL",
];

/// This process's environment as a map. A variable whose name or value is not valid Unicode is
/// left out.
pub fn process_env() -> HashMap<String, String> {
    std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect()
}

/// The host over the real machine for one session.
pub struct LiveHost<'s> {
    paths: Paths,
    base: Arc<HashMap<String, String>>,
    session: HashMap<String, String>,
    rates: Option<&'s RatesWriter>,
    /// The UTC offset, read once per host so one render sees one offset.
    utc_offset: Cell<Option<i64>>,
}

impl<'s> LiveHost<'s> {
    /// A host with the environment `base` (shared, so a process reads its own environment once)
    /// and the session's forwarded variables `session` over it.
    pub fn new(
        base: Arc<HashMap<String, String>>,
        session: HashMap<String, String>,
    ) -> LiveHost<'s> {
        let cwd = std::env::current_dir().unwrap_or_default();
        LiveHost {
            paths: Paths::new(Platform::host(), cwd.to_string_lossy()),
            base,
            session,
            rates: None,
            utc_offset: Cell::new(None),
        }
    }

    /// The host with its shared rate file written by `rates`; without one, every update of the file
    /// is dropped.
    pub fn with_rates(mut self, rates: &'s RatesWriter) -> LiveHost<'s> {
        self.rates = Some(rates);
        self
    }

    fn env_nonempty(&self, key: &str) -> Option<String> {
        self.env(key).filter(|v| !v.is_empty())
    }
}

pub(crate) fn fs_error(e: std::io::Error) -> FsError {
    match e.kind() {
        std::io::ErrorKind::NotFound => FsError::NotFound,
        _ => FsError::Other(e.to_string()),
    }
}

fn duration_ms(d: Duration) -> f64 {
    d.as_secs() as f64 * 1e3 + f64::from(d.subsec_nanos()) / 1e6
}

fn ms_since_epoch(t: SystemTime) -> f64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => duration_ms(d),
        Err(e) => -duration_ms(e.duration()),
    }
}

fn core_times(c: machine::CoreTimes) -> Value {
    json!({ "total": c.total, "idle": c.idle })
}

/// The path without a trailing separator, which the temp directory keeps on Windows.
fn without_trailing_sep(p: PathBuf) -> String {
    let s = p.to_string_lossy().into_owned();
    if s.len() > 1 && (s.ends_with('\\') || s.ends_with('/')) && !s.ends_with(":\\") {
        s[..s.len() - 1].to_string()
    } else {
        s
    }
}

impl Host for LiveHost<'_> {
    fn paths(&self) -> &Paths {
        &self.paths
    }

    fn utc_offset(&self) -> i64 {
        if let Some(offset) = self.utc_offset.get() {
            return offset;
        }
        let now = crate::now_ms().div_euclid(1000);
        let offset = machine::utc_offset(now).unwrap_or(0);
        self.utc_offset.set(Some(offset));
        offset
    }

    fn env(&self, key: &str) -> Option<String> {
        if let Some(v) = self.session.get(key) {
            return Some(v.clone());
        }
        if FORWARDED_ENV.contains(&key) {
            return None;
        }
        self.base.get(key).cloned()
    }

    fn default_runtime_dir(&mut self) -> String {
        without_trailing_sep(crate::env::default_runtime_dir(|k| self.env_nonempty(k)))
    }

    fn home_dir(&self) -> String {
        self.env_nonempty(crate::env::HOME_KEY).unwrap_or_default()
    }

    fn replayed(&mut self, _name: &str) -> Option<Result<Value, String>> {
        None
    }

    fn live(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        let err = |e: std::io::Error| format!("{name}: {e}");
        match name {
            "clock.wall" => Ok(json!(crate::now_ms())),
            "sys.clock" => {
                let now = args.as_f64().ok_or("sys.clock: no time given")?;
                let secs = now.floor() as i64;
                machine::time_of_day(secs)
                    .map(|s| num(s as f64))
                    .map_err(err)
            }
            "sys.cpu" => {
                let cores = machine::cpu_times().map_err(err)?;
                Ok(cores.into_iter().map(core_times).collect())
            }
            "sys.ram" => {
                let (free, total) = machine::memory().map_err(err)?;
                Ok(json!({ "free": free, "total": total }))
            }
            "sys.disk" => {
                let dir = match args.as_str() {
                    Some(d) => PathBuf::from(d),
                    None => std::env::current_dir().map_err(err)?,
                };
                let (blocks, bfree) = machine::disk(&dir).map_err(err)?;
                Ok(json!({ "blocks": blocks, "bfree": bfree }))
            }
            _ => Err(format!("no live read {name}")),
        }
    }

    fn read(&mut self, path: &str) -> Result<Vec<u8>, FsError> {
        std::fs::read(path).map_err(fs_error)
    }

    fn read_tail(&mut self, path: &str, most: usize) -> Result<Vec<u8>, FsError> {
        let mut bytes = Vec::new();
        let mut read = || {
            let mut file = std::fs::File::open(path)?;
            let start = file.metadata()?.len().saturating_sub(most as u64);
            file.seek(SeekFrom::Start(start))?;
            // Not more than asked for of a file that grows meanwhile.
            file.take(most as u64).read_to_end(&mut bytes)
        };
        read().map_err(fs_error)?;
        Ok(bytes)
    }

    fn write(&mut self, path: &str, bytes: &[u8]) -> Result<(), FsError> {
        crate::files::write_atomic_bytes(Path::new(path), bytes).map_err(fs_error)
    }

    fn remove(&mut self, path: &str) -> Result<(), FsError> {
        std::fs::remove_file(path).map_err(fs_error)
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), FsError> {
        std::fs::rename(from, to).map_err(fs_error)
    }

    fn stat(&mut self, path: &str) -> Result<FileStat, FsError> {
        let m = std::fs::metadata(path).map_err(fs_error)?;
        Ok(FileStat {
            is_dir: m.is_dir(),
            size: m.len(),
            mtime_ms: m.modified().map(ms_since_epoch).unwrap_or(0.0),
        })
    }

    fn read_dir(&mut self, path: &str) -> Result<Vec<DirEntry>, FsError> {
        let mut out = Vec::new();
        for e in std::fs::read_dir(path).map_err(fs_error)? {
            let e = e.map_err(fs_error)?;
            out.push(DirEntry {
                name: e.file_name().to_string_lossy().into_owned(),
                is_dir: e.file_type().is_ok_and(|t| t.is_dir()),
            });
        }
        Ok(out)
    }

    fn mkdir_all(&mut self, path: &str) -> Result<(), FsError> {
        std::fs::create_dir_all(path).map_err(fs_error)
    }

    fn read_shared(&mut self, path: &str) -> Result<Vec<u8>, FsError> {
        match self.rates {
            Some(rates) => rates.read(path).map_err(fs_error),
            None => self.read(path),
        }
    }

    /// Hands the update over to the writer's thread, which alone takes the file's lock.
    fn update_shared(&mut self, path: &str, update: Arc<dyn SharedUpdate>) -> Result<(), FsError> {
        let rates = self
            .rates
            .ok_or_else(|| FsError::Other("the host has no rate writer".to_owned()))?;
        rates.update(path, update).map_err(fs_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_temp_directory_loses_a_trailing_separator() {
        assert_eq!(without_trailing_sep(PathBuf::from("C:\\T\\")), "C:\\T");
        assert_eq!(without_trailing_sep(PathBuf::from("C:\\")), "C:\\");
        assert_eq!(without_trailing_sep(PathBuf::from("/tmp/x")), "/tmp/x");
    }
}
