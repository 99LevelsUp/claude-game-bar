//! What the daemon's threads share: its settings, how it stops, the files next to its endpoint and
//! the asset installs it runs in the background.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use gamebar_core::render::{RenderOptions, render_session};

use super::sessions::unrendered_ttl;
use crate::env::env_millis;
use crate::host::{AssetInstall, LiveHost};
use crate::identity::{self, Placed};
use crate::install::{Record, folders::fold};
use crate::ipc::{self, UserId};
use crate::{assets, reap};

/// 3.x's default for `GAMEBAR_MSYS_TTL`: how often the bash count is taken.
pub const DEFAULT_MSYS_TTL: Duration = Duration::from_secs(4);

/// How long a superseded verdict stands before the install record is read again.
pub const SUPERSEDED_TTL: Duration = Duration::from_secs(1);

/// The reaper: terminates stale statusLine wrappers and returns how many.
pub type ReapFn = Arc<dyn Fn() -> usize + Send + Sync>;

/// The render: a session's lines through the host, as `render_session` draws them.
pub type RenderFn = fn(&mut LiveHost<'_>, RenderOptions<'_>) -> Result<Vec<String>, String>;

/// The real render.
pub fn render_with_core(
    host: &mut LiveHost<'_>,
    options: RenderOptions<'_>,
) -> Result<Vec<String>, String> {
    render_session(host, options)
}

/// The real clock: seconds since the epoch, to the millisecond.
pub fn wall_clock() -> f64 {
    assets::now_ms() as f64 / 1000.0
}

/// Everything the daemon runs with, read once at its start. Only [`Config::from_process`] reads
/// the process's environment, so tests can run a daemon in-process with settings of their own.
#[derive(Clone)]
pub struct Config {
    pub install_id: String,
    pub runtime_dir: PathBuf,
    /// Where the asset store lives; `None` when no home directory is known.
    pub user_dir: Option<PathBuf>,
    /// The version folder the binary runs from, for a binary placed in an install.
    pub placed: Option<Placed>,
    /// The user this daemon runs as, and the only one it serves.
    pub user: UserId,
    /// `GAMEBAR_INERT=1`: no reaping, no reconciling, no asset fetching.
    pub inert: bool,
    /// `GAMEBAR_UNRENDERED_TTL`: a session not rendered this long is evicted.
    pub unrendered_ttl: Duration,
    /// `GAMEBAR_MSYS_TTL`: how often the bash count is taken, once for every session.
    pub msys_ttl: Duration,
    /// Whether the reaper runs (off under `GAMEBAR_MSYS_REAP=0` or `GAMEBAR_INERT=1`).
    pub reap_enabled: bool,
    /// `GAMEBAR_REAP_TICK`: the time between two reaper runs.
    pub reap_every: Duration,
    pub reap: ReapFn,
    /// The base every session's environment is built on: the daemon's own environment.
    pub base_env: Arc<HashMap<String, String>>,
    /// The folder holding `src/games/`.
    pub package_root: String,
    pub render: RenderFn,
    /// The time renders draw at, in seconds since the epoch, and the clock a stream's whole
    /// seconds follow.
    pub clock: fn() -> f64,
    /// Set to stop the daemon.
    pub stop: Arc<AtomicBool>,
}

impl Config {
    /// The settings from this process's environment and the binary's own place.
    pub fn from_process() -> std::io::Result<Config> {
        let user = ipc::current_user()?;
        let mut config = Config::from_vars(crate::host::process_env(), user);
        config.placed = identity::current().placed;
        Ok(config)
    }

    /// The settings from the variables in `vars`, which also become the base environment. The
    /// install id is `GAMEBAR_INSTALL_ID` when that is well formed, else the running binary's;
    /// nothing is placed (see [`Config::from_process`]).
    pub fn from_vars(vars: HashMap<String, String>, user: UserId) -> Config {
        let get = |k: &str| vars.get(k).filter(|v| !v.is_empty()).cloned();
        let install_id = get("GAMEBAR_INSTALL_ID")
            .map(|id| id.to_ascii_lowercase())
            .filter(|id| identity::is_install_id(id))
            .unwrap_or_else(|| identity::of_exe(&std::env::current_exe().unwrap_or_default()).id);
        let runtime_dir = get("GAMEBAR_RUNTIME_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| crate::env::default_runtime_dir(get));
        let user_dir = crate::env::user_dir_from(get);
        let inert = get("GAMEBAR_INERT").as_deref() == Some("1");
        let reap = reap::Settings::from_vars(|k| vars.get(k).cloned());
        Config {
            install_id,
            runtime_dir,
            user_dir,
            placed: None,
            user,
            inert,
            unrendered_ttl: unrendered_ttl(get("GAMEBAR_UNRENDERED_TTL").as_deref()),
            msys_ttl: env_millis(get("GAMEBAR_MSYS_TTL").as_deref(), DEFAULT_MSYS_TTL),
            reap_enabled: reap.enabled,
            reap_every: reap.every,
            reap: Arc::new(move || reap::reap_stale(reap)),
            base_env: Arc::new(vars),
            package_root: crate::env::package_root().to_string_lossy().into_owned(),
            render: render_with_core,
            clock: wall_clock,
            stop: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Whether this daemon is no longer its install's current version: it runs from a version
    /// folder, and the install record names another folder as current. A record that names none
    /// counts as naming this one, and a record that cannot be read retires nothing.
    pub fn superseded(&self) -> bool {
        let Some(placed) = &self.placed else {
            return false;
        };
        match Record::try_read(&placed.install_dir) {
            Ok(record) => record
                .current
                .is_some_and(|current| fold(&current) != fold(&placed.folder)),
            Err(_) => false,
        }
    }
}

/// The last superseded verdict and when it was taken, so that every session together costs one
/// read of the install record per [`SUPERSEDED_TTL`].
#[derive(Default)]
pub(super) struct Verdict(Mutex<Option<(Instant, bool)>>);

impl Verdict {
    /// The verdict at `now`: the kept one while it is younger than [`SUPERSEDED_TTL`], else the
    /// one `read` gives, kept from `now` on.
    pub(super) fn at(&self, now: Instant, read: impl FnOnce() -> bool) -> bool {
        let mut kept = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((taken, verdict)) = *kept
            && now.saturating_duration_since(taken) < SUPERSEDED_TTL
        {
            return verdict;
        }
        let verdict = read();
        *kept = Some((now, verdict));
        verdict
    }
}

/// Why the daemon stopped, or did not start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Exit {
    /// It answered a request after its install moved to another version.
    Retired,
    /// Its runtime directory went away, or on Windows was replaced by another of the same name.
    RuntimeDirGone,
    /// Its socket file went away or was replaced by another of the same name (Unix).
    EndpointGone,
    /// Someone set its stop flag.
    Stopped,
    /// A daemon of this user already holds the endpoint.
    AlreadyRunning,
    /// Another user holds the endpoint; the note for the tick is written.
    HeldByOtherUser,
    /// It could not start.
    Failed(String),
}

/// The stop flag, the first reason to stop, and the wake-up of threads sleeping until a stop.
pub(super) struct Stopper {
    flag: Arc<AtomicBool>,
    why: Mutex<Option<Exit>>,
    stopped: Condvar,
}

impl Stopper {
    pub(super) fn new(flag: Arc<AtomicBool>) -> Stopper {
        Stopper {
            flag,
            why: Mutex::new(None),
            stopped: Condvar::new(),
        }
    }

    /// Asks every thread to stop, for `why` unless another reason came first, and wakes the
    /// threads in [`Stopper::sleep`].
    pub(super) fn stop(&self, why: Exit) {
        let mut slot = self.why.lock().unwrap_or_else(|e| e.into_inner());
        slot.get_or_insert(why);
        self.flag.store(true, Ordering::SeqCst);
        self.stopped.notify_all();
    }

    pub(super) fn stopping(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }

    /// Sleeps `period`, or less when [`Stopper::stop`] is called; false once the daemon stops. A
    /// flag set from outside is seen at the end of the period or at the next `stop`.
    pub(super) fn sleep(&self, period: Duration) -> bool {
        let slot = self.why.lock().unwrap_or_else(|e| e.into_inner());
        let _ = self
            .stopped
            .wait_timeout_while(slot, period, |_| !self.stopping())
            .unwrap_or_else(|e| e.into_inner());
        !self.stopping()
    }

    /// Why the daemon stopped; [`Exit::Stopped`] when the flag was set from outside.
    pub(super) fn why(&self) -> Exit {
        let slot = self.why.lock().unwrap_or_else(|e| e.into_inner());
        slot.clone().unwrap_or(Exit::Stopped)
    }
}

/// The note a daemon leaves when another user holds its endpoint, next to the endpoint:
/// `gamebar-<16 hex>.held`. A tick that draws its own frame shows a warning while it is there; the
/// next daemon that takes the endpoint removes it.
pub fn held_file(runtime_dir: &Path, install_id: &str) -> PathBuf {
    ipc::endpoint_file(install_id, runtime_dir, "held")
}

/// Writes the held note: `{"reason": "endpoint held by another user", "pid": <this daemon>,
/// "time": <ms since the epoch>}`.
pub(super) fn write_held(file: &Path) -> std::io::Result<()> {
    let note = serde_json::json!({
        "reason": "endpoint held by another user",
        "pid": std::process::id(),
        "time": assets::now_ms(),
    });
    assets::write_atomic(file, &note.to_string())
}

/// Hands the asset installs renders ask for to the store, each on a thread of its own, one per
/// package at a time.
pub(super) struct Installer {
    store: Arc<assets::Store>,
    running: Arc<Mutex<HashSet<String>>>,
}

impl Installer {
    pub(super) fn new(user_dir: &Path) -> Installer {
        Installer {
            store: Arc::new(assets::Store::new(user_dir, false)),
            running: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    /// Starts the install a render asked for, unless it is not this binary's pin of the game or
    /// the same package is being installed already.
    pub(super) fn request(&self, install: &AssetInstall) {
        let Some(pin) = assets::pin(&install.game).filter(|p| p.key == install.key) else {
            return;
        };
        {
            let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
            if !running.insert(pin.key.clone()) {
                return;
            }
        }
        let store = Arc::clone(&self.store);
        let running = Arc::clone(&self.running);
        let started = std::thread::Builder::new()
            .name("gamebar-assets".into())
            .spawn(move || {
                let _ = store.install(pin, assets::now_ms(), false);
                let mut running = running.lock().unwrap_or_else(|e| e.into_inner());
                running.remove(&pin.key);
            });
        if started.is_err() {
            let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
            running.remove(&pin.key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(vars: &[(&str, &str)]) -> Config {
        let vars = vars
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Config::from_vars(vars, UserId(vec![1]))
    }

    #[test]
    fn the_settings_default_as_3x_does() {
        let c = config(&[("GAMEBAR_RUNTIME_DIR", "/run/x")]);
        assert_eq!(c.runtime_dir, PathBuf::from("/run/x"));
        assert_eq!(c.reap_every, reap::DEFAULT_REAP_EVERY);
        assert_eq!(c.msys_ttl, DEFAULT_MSYS_TTL);
        assert_eq!(c.unrendered_ttl, Duration::from_secs(3600));
        assert!(!c.inert && c.reap_enabled);
        assert!(identity::is_install_id(&c.install_id));
        assert!(config(&[("GAMEBAR_INERT", "1")]).inert);
    }

    #[test]
    fn a_reaper_period_of_zero_still_rests() {
        assert_eq!(
            config(&[("GAMEBAR_REAP_TICK", "0")]).reap_every,
            reap::MIN_REAP_EVERY
        );
        let c = config(&[("GAMEBAR_REAP_TICK", "60000")]);
        assert_eq!(c.reap_every, Duration::from_secs(60));
    }

    #[test]
    fn a_verdict_is_read_at_most_once_per_ttl() {
        let verdict = Verdict::default();
        let reads = std::cell::Cell::new(0);
        let read = |answer: bool| {
            reads.set(reads.get() + 1);
            answer
        };
        let t0 = Instant::now();
        assert!(!verdict.at(t0, || read(false)));
        assert!(!verdict.at(t0 + SUPERSEDED_TTL / 2, || read(true)));
        assert_eq!(reads.get(), 1);
        assert!(verdict.at(t0 + SUPERSEDED_TTL, || read(true)));
        assert_eq!(reads.get(), 2);
    }

    #[test]
    fn a_stop_wakes_a_sleeping_thread() {
        let stopper = Arc::new(Stopper::new(Arc::new(AtomicBool::new(false))));
        assert!(stopper.sleep(Duration::from_millis(1)));
        let sleeper = Arc::clone(&stopper);
        let t = std::thread::spawn(move || sleeper.sleep(Duration::from_secs(60)));
        std::thread::sleep(Duration::from_millis(50));
        let stopped = Instant::now();
        stopper.stop(Exit::Stopped);
        assert!(!t.join().unwrap());
        assert!(stopped.elapsed() < Duration::from_secs(10));
    }

    /// A config placed as `folder` in a temporary install, and that install's directory.
    fn placed(folder: &str) -> (tempfile::TempDir, PathBuf, Config) {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("install");
        std::fs::create_dir(&dir).unwrap();
        let mut c = config(&[]);
        c.placed = Some(Placed {
            install_dir: dir.clone(),
            folder: folder.to_owned(),
        });
        (tmp, dir, c)
    }

    fn write_current(dir: &Path, current: Option<&str>) {
        Record {
            current: current.map(str::to_owned),
            ..Record::default()
        }
        .write(dir)
        .unwrap();
    }

    #[test]
    fn a_daemon_not_placed_in_an_install_never_retires() {
        assert!(!config(&[]).superseded());
    }

    #[test]
    fn a_record_that_names_no_other_folder_retires_nothing() {
        let (_tmp, dir, c) = placed("4.0.0-abc");
        assert!(!c.superseded(), "no record file");
        write_current(&dir, None);
        assert!(!c.superseded(), "no current folder");
        write_current(&dir, Some("4.0.0-abc"));
        assert!(!c.superseded(), "this folder is current");
        // Windows folder names ignore case; elsewhere another case is another folder.
        write_current(&dir, Some("4.0.0-ABC"));
        assert_eq!(c.superseded(), !cfg!(windows));
    }

    #[test]
    fn a_record_that_cannot_be_read_retires_nothing() {
        let (_tmp, dir, c) = placed("4.0.0-abc");
        std::fs::create_dir(dir.join(crate::install::record::RECORD_FILE)).unwrap();
        assert!(!c.superseded());
    }

    #[test]
    fn a_record_that_names_another_folder_retires() {
        let (_tmp, dir, c) = placed("4.0.0-abc");
        write_current(&dir, Some("4.0.1-def"));
        assert!(c.superseded());
    }

    #[test]
    fn a_well_formed_install_id_setting_names_the_install() {
        let c = config(&[("GAMEBAR_INSTALL_ID", "ABCDEF0123")]);
        assert_eq!(c.install_id, "abcdef0123");
        let c = config(&[("GAMEBAR_INSTALL_ID", "../x")]);
        assert_ne!(c.install_id, "../x");
    }
}
