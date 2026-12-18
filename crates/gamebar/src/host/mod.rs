//! The host over the real machine: the [`Host`] a render reads from and writes to when it draws a
//! live session.
//!
//! A [`LiveHost`] is made for one render (or one session's renders) and holds:
//! - the session's environment: a base (normally this process's environment, [`process_env`])
//!   with the session's forwarded variables over it. A name in [`FORWARDED_ENV`] the session
//!   leaves unset is unset for the render, whatever the base says, as 3.x's daemon builds each
//!   session's environment (`sessionEnv` in `src/daemon.js`);
//! - Node's `path` for the platform it runs on, with the package root (the folder holding
//!   `src/games/`) as the directory paths resolve from;
//! - the asset installs the render asked for, queued for the caller to drain
//!   ([`LiveHost::take_installs`]): a render never fetches anything itself;
//! - the script host its scripts run in ([`ScriptHost`]), lent by the caller, which keeps it for
//!   the life of the process as 3.x keeps its script host, and the pass the scripts' time comes
//!   from.
//!
//! Files are read and written with `std::fs`; a write goes through a temporary file, so a reader
//! never sees it half written. The live reads are answered from the operating system
//! ([`machine`]) and the clock.

pub mod machine;

use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gamebar_core::host::{DirEntry, FileStat, FsError, Host, SharedUpdate};

use crate::lock::FileLock;
use gamebar_core::js::Value;
use gamebar_core::path::{Paths, Platform};
use gamebar_core::script::batch::ScriptRunner;
use gamebar_core::skin::scripts::PASS_BUDGET_MS;

/// The variables a session forwards to the render, each setting under both its names, in 3.x's
/// order (`FORWARDED_ENV` in `src/platform/env.js`). The old name of `GAMEBAR_STATE` is
/// `MUGSHOT_STATE`; every other setting's is `DOOMBAR_<key>`.
pub const FORWARDED_ENV: &[&str] = &[
    "COLUMNS",
    "LINES",
    "GAMEBAR_PRESET",
    "DOOMBAR_PRESET",
    "GAMEBAR_THEME",
    "DOOMBAR_THEME",
    "GAMEBAR_SKIN",
    "DOOMBAR_SKIN",
    "GAMEBAR_TEXT_OVERFLOW",
    "DOOMBAR_TEXT_OVERFLOW",
    "GAMEBAR_INDENT",
    "DOOMBAR_INDENT",
    "GAMEBAR_FRAME_WINDOW",
    "DOOMBAR_FRAME_WINDOW",
    "GAMEBAR_STATE",
    "MUGSHOT_STATE",
    "GAMEBAR_EVENTS",
    "DOOMBAR_EVENTS",
    "GAMEBAR_LLMLINGUA",
    "DOOMBAR_LLMLINGUA",
    "GAMEBAR_SAVINGS_STATE",
    "DOOMBAR_SAVINGS_STATE",
    "GAMEBAR_MAX_ROWS",
    "DOOMBAR_MAX_ROWS",
    "GAMEBAR_CAPTURE",
    "DOOMBAR_CAPTURE",
    "CLAUDE_CODE_TASK_LIST_ID",
    "CLAUDE_CONFIG_DIR",
    "WT_SESSION",
    "TERM_PROGRAM",
    "TMUX",
    "GAMEBAR_GLYPHS",
    "DOOMBAR_GLYPHS",
    "TERM",
    "VTE_VERSION",
];

/// This process's environment as a map. A variable whose name or value is not valid Unicode is
/// left out.
pub fn process_env() -> HashMap<String, String> {
    std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect()
}

/// An asset install a render asked for: the game, its folder and the store key of the pinned
/// package (`<game>@<version>`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetInstall {
    pub game: String,
    pub dir: String,
    pub key: String,
}

/// 3.x's script host and the pass its time comes from. The runner keeps which scripts are off for
/// as long as it lives, so the caller keeps one for the life of the process. The pass is shared
/// by every session rendered in it: [`ScriptHost::start_pass`] starts the next one, and the time
/// each batch takes on the real clock comes off it, whether the batch succeeds or not.
pub struct ScriptHost {
    runner: ScriptRunner,
    budget_ms: f64,
    spent_ms: f64,
}

impl ScriptHost {
    /// A script host whose passes give `PASS_BUDGET_MS`.
    pub fn new() -> ScriptHost {
        ScriptHost::with_budget(PASS_BUDGET_MS)
    }

    /// A script host whose passes give `budget_ms`.
    pub fn with_budget(budget_ms: f64) -> ScriptHost {
        let start = Instant::now();
        ScriptHost {
            runner: ScriptRunner::new(move || start.elapsed().as_secs_f64() * 1000.0),
            budget_ms,
            spent_ms: 0.0,
        }
    }

    /// Starts a new pass, with its whole budget left.
    pub fn start_pass(&mut self) {
        self.spent_ms = 0.0;
    }

    /// The milliseconds left of the pass.
    pub fn left_ms(&self) -> f64 {
        self.budget_ms - self.spent_ms
    }
}

impl Default for ScriptHost {
    fn default() -> ScriptHost {
        ScriptHost::new()
    }
}

/// The host over the real machine for one session.
pub struct LiveHost<'s> {
    paths: Paths,
    base: Arc<HashMap<String, String>>,
    session: HashMap<String, String>,
    scripts: Option<&'s mut ScriptHost>,
    installs: Vec<AssetInstall>,
    /// The UTC offset, read once per host so one render sees one offset.
    utc_offset: Cell<Option<i64>>,
}

impl<'s> LiveHost<'s> {
    /// A host for the package at `package_root` with the environment `base` (shared, so a daemon
    /// reads its own environment once) and the session's forwarded variables `session` over it. Without a script host ([`LiveHost::with_scripts`])
    /// the pass has no time left and every script call is skipped.
    pub fn new(
        package_root: &str,
        base: Arc<HashMap<String, String>>,
        session: HashMap<String, String>,
    ) -> LiveHost<'s> {
        LiveHost {
            paths: Paths::new(Platform::host(), package_root),
            base,
            session,
            scripts: None,
            installs: Vec::new(),
            utc_offset: Cell::new(None),
        }
    }

    /// The host with its scripts run in `scripts`.
    pub fn with_scripts(mut self, scripts: &'s mut ScriptHost) -> LiveHost<'s> {
        self.scripts = Some(scripts);
        self
    }

    /// The asset installs asked for since the last call, in order.
    pub fn take_installs(&mut self) -> Vec<AssetInstall> {
        std::mem::take(&mut self.installs)
    }

    fn env_nonempty(&self, key: &str) -> Option<String> {
        self.env(key).filter(|v| !v.is_empty())
    }

    fn scripts_run(&mut self, args: &Value) -> Result<Value, String> {
        let scripts = self.scripts.take().ok_or("no script host")?;
        let started = Instant::now();
        let results = scripts.runner.run_batch(self, args);
        scripts.spent_ms += started.elapsed().as_secs_f64() * 1000.0;
        self.scripts = Some(scripts);
        results
    }

    fn queue_install(&mut self, args: &Value) -> Value {
        let text = |k: &str| args.get(k).as_str().unwrap_or_default().to_string();
        self.installs.push(AssetInstall {
            game: text("game"),
            dir: text("dir"),
            key: text("key"),
        });
        Value::Undefined
    }
}

/// How long an update of a shared file waits for another process's lock before it skips its write.
/// The write it waits for is one small file, so the lock is held for a few milliseconds; one held
/// longer belongs to a process that is stuck, and a frame does not wait for it.
pub const SHARED_LOCK_WAIT: Duration = Duration::from_millis(50);

fn fs_error(e: std::io::Error) -> FsError {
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
    gamebar_core::obj! { "total" => c.total, "idle" => c.idle }
}

/// Node's `os.tmpdir()` drops a trailing separator; the temp directory keeps one on Windows.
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
        let now = crate::assets::now_ms().div_euclid(1000);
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
            "clock.wall" => Ok(Value::Num(crate::assets::now_ms() as f64)),
            "sys.clock" => {
                let now = args.as_num().ok_or("sys.clock: no time given")?;
                if !now.is_finite() {
                    return Ok(Value::Num(f64::NAN));
                }
                // `new Date(now * 1000)` keeps whole milliseconds; its seconds are whole too.
                let secs = ((now * 1000.0).trunc() as i64).div_euclid(1000);
                machine::time_of_day(secs)
                    .map(|s| Value::Num(s as f64))
                    .map_err(err)
            }
            "sys.cpu" => {
                let cores = machine::cpu_times().map_err(err)?;
                Ok(Value::Arr(cores.into_iter().map(core_times).collect()))
            }
            "sys.ram" => {
                let (free, total) = machine::memory().map_err(err)?;
                Ok(gamebar_core::obj! { "free" => free, "total" => total })
            }
            "sys.disk" => {
                let dir = match args.as_str() {
                    Some(d) => PathBuf::from(d),
                    None => std::env::current_dir().map_err(err)?,
                };
                let (blocks, bfree) = machine::disk(&dir).map_err(err)?;
                Ok(gamebar_core::obj! { "blocks" => blocks, "bfree" => bfree })
            }
            "assets.usage" => Ok(Value::str(crate::identity::current().id)),
            "assets.install" => Ok(self.queue_install(args)),
            "scripts.left" => Ok(Value::Num(
                self.scripts.as_ref().map_or(0.0, |s| s.left_ms()),
            )),
            "scripts.run" => self.scripts_run(args),
            _ => Err(format!("no live read {name}")),
        }
    }

    fn read(&mut self, path: &str) -> Result<Vec<u8>, FsError> {
        std::fs::read(path).map_err(fs_error)
    }

    fn write(&mut self, path: &str, bytes: &[u8]) -> Result<(), FsError> {
        crate::assets::write_atomic_bytes(Path::new(path), bytes).map_err(fs_error)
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

    /// The update under the file lock of `<path>.lock`, a sibling that is never deleted, so the
    /// readers of the shared file never meet it. A lock still held after [`SHARED_LOCK_WAIT`]
    /// skips the update: a frame never waits longer for another process's write.
    fn update_shared(&mut self, path: &str, update: &mut SharedUpdate<'_>) -> Result<(), FsError> {
        let _lock = FileLock::acquire(Path::new(&format!("{path}.lock")), SHARED_LOCK_WAIT)
            .map_err(fs_error)?;
        let current = match self.read(path) {
            Ok(bytes) => Some(bytes),
            Err(FsError::NotFound) => None,
            Err(e) => return Err(e),
        };
        match update(current.as_deref()) {
            Some(bytes) => self.write(path, &bytes),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_forwarded_names_are_3x_list() {
        assert_eq!(FORWARDED_ENV.len(), 35);
        assert!(FORWARDED_ENV.contains(&"MUGSHOT_STATE"));
        assert!(!FORWARDED_ENV.contains(&"DOOMBAR_STATE"));
        let unique: std::collections::HashSet<_> = FORWARDED_ENV.iter().collect();
        assert_eq!(unique.len(), FORWARDED_ENV.len());
    }

    #[test]
    fn the_temp_directory_loses_a_trailing_separator() {
        assert_eq!(without_trailing_sep(PathBuf::from("C:\\T\\")), "C:\\T");
        assert_eq!(without_trailing_sep(PathBuf::from("C:\\")), "C:\\");
        assert_eq!(without_trailing_sep(PathBuf::from("/tmp/x")), "/tmp/x");
    }
}
