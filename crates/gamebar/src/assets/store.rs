//! The store of installed asset packages, `<user dir>/assets/`, in 3.x's layout and with 3.x's
//! lock, retry marker, usage records and cleanup, so a 3.x bar and this binary share it:
//!
//! - `<store>/<game>@<version>/node_modules/@claude-game-bar/<game>/` is one installed version;
//! - `<store>/install.lock` (`{pid, time}`) is held by the process installing or cleaning up; it is
//!   stale when that process is gone or after 10 minutes, and is then taken over;
//! - `<store>/<game>@<version>.retry` (`{until, reason}`) holds back a failed install for 10
//!   minutes;
//! - `<user dir>/usage-<hash>.json` records, per installation, which versions each drawn skin used;
//!   a version no skin drawn within 30 days used is removed by the cleanup, as is a temporary
//!   folder (`.tmp-<pid>-...`) whose process is gone.
//!
//! An inert store (`GAMEBAR_INERT=1` at the caller) fetches nothing, takes no lock and writes no
//! file; it still finds what is there.

use std::collections::hash_map::RandomState;
use std::collections::{BTreeSet, HashMap};
use std::fs::{self, OpenOptions};
use std::hash::{BuildHasher, Hasher};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use serde_json::{Value, json};

use super::fetch::{self, NPM_REGISTRY};
use super::{Pin, checkout_root, is_version_dir, unpack};

/// How long a failed install is held back.
pub const RETRY_MS: i64 = 10 * 60 * 1000;
/// When the store's lock counts as abandoned even though its process lives.
pub const LOCK_STALE_MS: i64 = 10 * 60 * 1000;
/// How long a version a drawn skin used is kept.
pub const USAGE_KEEP_MS: i64 = 30 * 24 * 3600 * 1000;
/// How often one skin's use is written.
pub const USAGE_EVERY_MS: i64 = 60 * 1000;

const LOCK_FILE: &str = "install.lock";
const TMP_PREFIX: &str = ".tmp-";

/// A failed install's marker while it holds: retry from `until` (ms since the epoch).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Retry {
    pub until: i64,
    pub reason: String,
}

/// What made an install fail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    /// The download: the network, TLS, the registry's answer, the size cap.
    Fetch,
    /// The download is whole but does not hash to the pin.
    Integrity,
    /// The verified tarball holds something the store does not take.
    Unpack,
    /// The store's folder could not be written.
    Store,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub kind: FailureKind,
    /// What the retry marker records and the bar may show.
    pub reason: String,
}

/// How an install ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Install {
    /// Fetched, verified and stored; the package's folder.
    Installed(PathBuf),
    /// It was there already; the package's folder.
    Present(PathBuf),
    /// Another process holds the store's lock.
    Locked,
    /// An earlier install failed under 10 minutes ago.
    Retry(Retry),
    /// It failed; a retry marker holds the next attempt back.
    Failed(Failure),
    /// The store is inert: nothing was done.
    Inert,
}

/// Where a game's assets are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    /// In the checkout's `packages/<game>/`.
    Checkout(PathBuf),
    /// In the store, at the pinned version.
    Installed(PathBuf),
    /// Nowhere, and the game pins no package to install.
    Unpinned,
    /// Not installed yet; the pinned version can be installed.
    Missing,
}

/// What the cleanup removed, or why it did not run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Removal {
    pub removed: Vec<String>,
    pub skipped: Option<String>,
}

/// The asset store of one user directory.
#[derive(Debug)]
pub struct Store {
    user_dir: PathBuf,
    dir: PathBuf,
    inert: bool,
    registry: String,
    /// The usage last written by this process: `<file>|<skin>` -> (packages joined, time).
    usage_written: Mutex<HashMap<String, (String, i64)>>,
}

impl Store {
    /// The store of `user_dir` (`<user dir>/assets`), fetching from the npm registry. An `inert`
    /// store fetches nothing, takes no lock and writes no file.
    pub fn new(user_dir: impl Into<PathBuf>, inert: bool) -> Store {
        let user_dir = user_dir.into();
        Store {
            dir: user_dir.join("assets"),
            user_dir,
            inert,
            registry: NPM_REGISTRY.to_owned(),
            usage_written: Mutex::new(HashMap::new()),
        }
    }

    /// The same store fetching from the registry at `base` (a local fixture in tests).
    pub fn with_registry(mut self, base: impl Into<String>) -> Store {
        self.registry = base.into();
        self
    }

    /// The store's folder, `<user dir>/assets`.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The folder of `pin`'s package in the store, when it is installed.
    pub fn installed_root(&self, pin: &Pin) -> Option<PathBuf> {
        let dir = package_dir(&self.dir.join(&pin.key), pin);
        dir.is_dir().then_some(dir)
    }

    /// The retry marker of `pin` while it holds at `now`.
    pub fn retry_state(&self, pin: &Pin, now: i64) -> Option<Retry> {
        let text = fs::read_to_string(self.retry_file(pin)).ok()?;
        let marker: Value = serde_json::from_str(&text).ok()?;
        let until = marker.get("until")?.as_f64().filter(|u| u.is_finite())?;
        if (now as f64) >= until {
            return None;
        }
        let reason = marker.get("reason").and_then(Value::as_str).unwrap_or("");
        Some(Retry {
            until: until as i64,
            reason: reason.to_owned(),
        })
    }

    /// Where game `game`'s assets are: first a checkout's `packages/<game>/` (when the bar runs from
    /// a checkout whose packages live in `packages_root`), then the store at the version `pin`
    /// names. Reads only.
    pub fn locate(&self, game: &str, pin: Option<&Pin>, packages_root: Option<&Path>) -> Found {
        if let Some(root) = packages_root.and_then(|p| checkout_root(game, p)) {
            return Found::Checkout(root);
        }
        match pin.filter(|p| p.game == game) {
            None => Found::Unpinned,
            Some(pin) => self
                .installed_root(pin)
                .map_or(Found::Missing, Found::Installed),
        }
    }

    /// [`Store::locate`], installing the pinned version when it is missing. `Ok` is never
    /// [`Found::Missing`]; an install that leaves it missing is the `Err`.
    pub fn need(
        &self,
        game: &str,
        pin: Option<&Pin>,
        packages_root: Option<&Path>,
        now: i64,
    ) -> Result<Found, Install> {
        match (self.locate(game, pin, packages_root), pin) {
            (Found::Missing, Some(pin)) => match self.install(pin, now, false) {
                Install::Installed(root) | Install::Present(root) => Ok(Found::Installed(root)),
                other => Err(other),
            },
            (found, _) => Ok(found),
        }
    }

    /// Installs the version `pin` names unless it is there already. `now` (ms since the epoch)
    /// stamps the lock and the retry marker; `ignore_retry` installs even while an earlier failure
    /// holds the retry back (an install the user asked for).
    pub fn install(&self, pin: &Pin, now: i64, ignore_retry: bool) -> Install {
        if self.inert {
            return Install::Inert;
        }
        if let Some(root) = self.installed_root(pin) {
            return Install::Present(root);
        }
        if let Err(e) = fs::create_dir_all(&self.dir) {
            return Install::Failed(Failure {
                kind: FailureKind::Store,
                reason: e.to_string(),
            });
        }
        let Some(_lock) = Lock::claim(self.dir.join(LOCK_FILE), now) else {
            return Install::Locked;
        };
        if let Some(root) = self.installed_root(pin) {
            return Install::Present(root);
        }
        if !ignore_retry && let Some(retry) = self.retry_state(pin, now) {
            return Install::Retry(retry);
        }
        self.install_pinned(pin, now)
    }

    /// Fetches, verifies and unpacks `pin` into a fresh folder of the store, which becomes
    /// `<game>@<version>`. The caller holds the lock.
    fn install_pinned(&self, pin: &Pin, now: i64) -> Install {
        let tmp = self.dir.join(format!(
            "{TMP_PREFIX}{}-{:016x}",
            std::process::id(),
            RandomState::new().build_hasher().finish()
        ));
        let outcome = self.fetch_into(pin, &tmp).and_then(|()| {
            let target = self.dir.join(&pin.key);
            match fs::rename(&tmp, &target) {
                Ok(()) => Ok(Install::Installed(package_dir(&target, pin))),
                // Another process stored it first.
                Err(_) if self.installed_root(pin).is_some() => {
                    Ok(Install::Present(package_dir(&target, pin)))
                }
                Err(e) => Err(Failure {
                    kind: FailureKind::Store,
                    reason: e.to_string(),
                }),
            }
        });
        if tmp.exists() {
            let _ = fs::remove_dir_all(&tmp);
        }
        match outcome {
            Ok(done) => {
                let _ = fs::remove_file(self.retry_file(pin));
                done
            }
            Err(failure) => {
                let marker = json!({ "until": now + RETRY_MS, "reason": failure.reason });
                // A store that cannot be written keeps no marker; the failure stands.
                let _ = write_atomic(&self.retry_file(pin), &marker.to_string());
                Install::Failed(failure)
            }
        }
    }

    /// Downloads `pin`'s tarball, checks the whole file against the pin, and only then unpacks
    /// it into `tmp`.
    fn fetch_into(&self, pin: &Pin, tmp: &Path) -> Result<(), Failure> {
        let fail = |kind, reason: String| Failure { kind, reason };
        let bytes = fetch::download(&fetch::tarball_url(&self.registry, pin))
            .map_err(|r| fail(FailureKind::Fetch, r))?;
        if !fetch::matches_integrity(&bytes, &pin.integrity) {
            return Err(fail(
                FailureKind::Integrity,
                "its integrity is not the pinned one".to_owned(),
            ));
        }
        fs::create_dir(tmp).map_err(|e| fail(FailureKind::Store, e.to_string()))?;
        let dest = package_dir(tmp, pin);
        fs::create_dir_all(&dest).map_err(|e| fail(FailureKind::Store, e.to_string()))?;
        match unpack::unpack(&bytes, &dest) {
            Ok(0) => Err(fail(FailureKind::Unpack, "it holds no files".to_owned())),
            Ok(_) => Ok(()),
            Err(reason) => Err(fail(FailureKind::Unpack, reason)),
        }
    }

    fn retry_file(&self, pin: &Pin) -> PathBuf {
        self.dir.join(format!("{}.retry", pin.key))
    }

    /// The usage record of the installation whose root hashes to `hash`.
    pub fn usage_file(&self, hash: &str) -> PathBuf {
        self.user_dir.join(format!("usage-{hash}.json"))
    }

    /// Records that `skin` was drawn at `now` with the store versions (`<game>@<version>`)
    /// `packages` of its chain, in the record of the installation `hash` (lowercase hex). At most
    /// once a minute per skin, and nothing for a skin that uses no package. Returns whether it
    /// wrote.
    pub fn record_usage(&self, skin: &str, packages: &[String], hash: &str, now: i64) -> bool {
        if self.inert
            || hash.is_empty()
            || !hash
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        {
            return false;
        }
        let list: Vec<String> = packages
            .iter()
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if list.is_empty() {
            return false;
        }
        let file = self.usage_file(hash);
        let sig = list.join(",");
        let memo = format!("{}|{skin}", file.display());
        let mut written = self.usage_written.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((seen, time)) = written.get(&memo)
            && fresh(seen, Some(*time as f64), &sig, now)
        {
            return false;
        }
        let mut data = fs::read_to_string(&file)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .filter(|d| d.get("skins").is_some_and(Value::is_object))
            .unwrap_or_else(|| json!({ "skins": {} }));
        let Some(skins) = data.get_mut("skins").and_then(Value::as_object_mut) else {
            return false;
        };
        if let Some(cur) = skins.get(skin) {
            let time = cur.get("time").and_then(Value::as_f64);
            if let Some(seen) = cur.get("packages").and_then(Value::as_array) {
                let seen: Vec<String> = seen.iter().map(js_string).collect();
                if fresh(&seen.join(","), time, &sig, now) {
                    written.insert(memo, (sig, time.unwrap_or(0.0) as i64));
                    return false;
                }
            }
        }
        skins.insert(skin.to_owned(), json!({ "time": now, "packages": list }));
        if fs::create_dir_all(&self.user_dir).is_err()
            || write_atomic(&file, &data.to_string()).is_err()
        {
            return false;
        }
        written.insert(memo, (sig, now));
        true
    }

    /// Every store version a skin drawn within 30 days of `now` used, by any installation's record.
    pub fn used_packages(&self, now: i64) -> BTreeSet<String> {
        let mut used = BTreeSet::new();
        let Ok(entries) = fs::read_dir(&self.user_dir) else {
            return used;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(hash) = name
                .strip_prefix("usage-")
                .and_then(|n| n.strip_suffix(".json"))
            else {
                continue;
            };
            if hash.is_empty() || !hash.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')) {
                continue;
            }
            let Some(data) = fs::read_to_string(entry.path())
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            else {
                continue;
            };
            let Some(skins) = data.get("skins").and_then(Value::as_object) else {
                continue;
            };
            for skin in skins.values() {
                let recent = skin
                    .get("time")
                    .and_then(Value::as_f64)
                    .is_some_and(|t| t.is_finite() && (now as f64) - t < USAGE_KEEP_MS as f64);
                if let (true, Some(packages)) =
                    (recent, skin.get("packages").and_then(Value::as_array))
                {
                    used.extend(packages.iter().filter_map(Value::as_str).map(str::to_owned));
                }
            }
        }
        used
    }

    /// Removes the store's versions that neither `keep` (the saved skin's chain) nor a skin drawn
    /// within 30 days of `now` uses, and temporary folders whose install process is gone. Skips
    /// while an install holds the store.
    pub fn remove_unused(&self, now: i64, keep: &[String]) -> Removal {
        if self.inert {
            return Removal {
                removed: Vec::new(),
                skipped: Some("the store is inert".to_owned()),
            };
        }
        if !self.dir.is_dir() {
            return Removal::default();
        }
        let Some(_lock) = Lock::claim(self.dir.join(LOCK_FILE), now) else {
            return Removal {
                removed: Vec::new(),
                skipped: Some("an install of assets is running".to_owned()),
            };
        };
        let mut used = self.used_packages(now);
        used.extend(keep.iter().cloned());
        let mut removed = Vec::new();
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return Removal::default();
        };
        for entry in entries.flatten() {
            if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(pid) = tmp_pid(&name) {
                if !pid.is_some_and(alive) {
                    let _ = fs::remove_dir_all(entry.path());
                }
                continue;
            }
            if !is_version_dir(&name) || used.contains(&name) {
                continue;
            }
            if fs::remove_dir_all(entry.path()).is_ok() {
                let _ = fs::remove_file(self.dir.join(format!("{name}.retry")));
                removed.push(name);
            }
        }
        removed.sort();
        Removal {
            removed,
            skipped: None,
        }
    }
}

/// The folder of `pin`'s package inside a store folder: `<folder>/node_modules/@scope/<game>`.
fn package_dir(folder: &Path, pin: &Pin) -> PathBuf {
    pin.package
        .split('/')
        .fold(folder.join("node_modules"), |p, s| p.join(s))
}

/// For a temporary folder's name (`.tmp-<pid>-...`), `Some` of its process id (`None` inside when
/// the digits are no process id); `None` for any other name.
fn tmp_pid(name: &str) -> Option<Option<u32>> {
    let rest = name.strip_prefix(TMP_PREFIX)?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 || rest.as_bytes().get(digits) != Some(&b'-') {
        return None;
    }
    Some(rest[..digits].parse().ok())
}

/// Was `seen` (packages joined, at `time`) written for `sig` under a minute before `now`?
fn fresh(seen: &str, time: Option<f64>, sig: &str, now: i64) -> bool {
    let now = now as f64;
    time.is_some_and(|t| seen == sig && now >= t && now - t < USAGE_EVERY_MS as f64)
}

/// A JSON value as JavaScript's `Array.prototype.join` writes it.
fn js_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Writes `text` to `file` through a temporary file beside it, as 3.x's `writeAtomic`.
fn write_atomic(file: &Path, text: &str) -> io::Result<()> {
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let tmp = PathBuf::from(tmp);
    let result = fs::write(&tmp, text).and_then(|()| fs::rename(&tmp, file));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// The store's lock, held by this process until dropped.
struct Lock {
    path: PathBuf,
}

/// What a lock file says.
struct Held {
    pid: Option<u32>,
    /// The time it names, or for an unreadable file its modification time.
    time: Option<f64>,
    unreadable: bool,
}

impl Lock {
    /// Takes the lock at `path` for this process, or takes over a stale one: one whose process is
    /// gone, or one older than [`LOCK_STALE_MS`] at `now`. An unreadable lock (just created and not
    /// written yet, or broken) is aged by its modification time against the clock. `None` while
    /// another holds it.
    fn claim(path: PathBuf, now: i64) -> Option<Lock> {
        let body = json!({ "pid": std::process::id(), "time": now }).to_string();
        match write_new(&path, &body) {
            Ok(()) => return Some(Lock { path }),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(_) => return None,
        }
        if let Some(held) = read_lock(&path) {
            let age = if held.unreadable {
                held.time.map(|t| super::now_ms() as f64 - t)
            } else {
                held.time.map(|t| now as f64 - t)
            };
            let holder = held.unreadable || held.pid.is_some_and(alive);
            if holder && age.is_some_and(|a| a < LOCK_STALE_MS as f64) {
                return None;
            }
        }
        let _ = fs::remove_file(&path);
        write_new(&path, &body).ok().map(|()| Lock { path })
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        if read_lock(&self.path).is_some_and(|h| h.pid == Some(std::process::id())) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn write_new(path: &Path, body: &str) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(body.as_bytes()).inspect_err(|_| {
        let _ = fs::remove_file(path);
    })
}

fn read_lock(path: &Path) -> Option<Held> {
    if let Some(v) = fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
    {
        return Some(Held {
            pid: v
                .get("pid")
                .and_then(Value::as_u64)
                .and_then(|p| u32::try_from(p).ok()),
            time: v.get("time").and_then(Value::as_f64),
            unreadable: false,
        });
    }
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    let ms = modified
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_millis() as f64);
    Some(Held {
        pid: None,
        time: Some(ms),
        unreadable: true,
    })
}

/// Is process `pid` alive? A process of another user still counts. Asked of the system directly,
/// never through a shell or a process listing.
pub fn alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    alive_os(pid)
}

#[cfg(unix)]
fn alive_os(pid: u32) -> bool {
    let Ok(pid) = i32::try_from(pid) else {
        return false;
    };
    // SAFETY: signal 0 only checks that the process exists and may be signalled.
    if unsafe { libc::kill(pid, 0) } == 0 {
        return true;
    }
    io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(windows)]
fn alive_os(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_ACCESS_DENIED, GetLastError, STILL_ACTIVE,
    };
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    // SAFETY: the handle is checked before use and closed once; the exit code is written into a
    // local.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(handle, &mut code);
        CloseHandle(handle);
        ok == 0 || code == STILL_ACTIVE as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_process_is_alive_and_an_exited_one_is_not() {
        assert!(alive(std::process::id()));
        assert!(!alive(0));
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--list")
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        child.wait().unwrap();
        assert!(!alive(pid));
    }

    #[test]
    fn temporary_folders_name_their_process() {
        assert_eq!(tmp_pid(".tmp-123-abc"), Some(Some(123)));
        assert_eq!(tmp_pid(".tmp-99999999999-x"), Some(None));
        assert_eq!(tmp_pid(".tmp-x-1"), None);
        assert_eq!(tmp_pid(".tmp-12"), None);
        assert_eq!(tmp_pid("doom@1.0.0"), None);
    }

    #[test]
    fn an_unreadable_lock_is_aged_by_its_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(LOCK_FILE);
        fs::write(&path, "").unwrap();
        // Just created: respected, whatever time the caller passes.
        assert!(Lock::claim(path.clone(), i64::MAX / 2).is_none());
        let old = SystemTime::now() - std::time::Duration::from_secs(11 * 60);
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(old)
            .unwrap();
        let lock = Lock::claim(path.clone(), super::super::now_ms());
        assert!(lock.is_some());
        drop(lock);
        assert!(!path.exists());
    }
}
