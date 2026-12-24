//! The store of installed packages, with its layout, lock and retry marker:
//!
//! - `<store>/<name>@<version>/` is one installed version;
//! - `<store>/install.lock` (`{pid, time}`) is held by the process installing; it is stale when
//!   that process is gone or after 10 minutes, and is then taken over;
//! - `<store>/<name>@<version>.retry` (`{until, reason}`) holds back a failed install for 10
//!   minutes;
//! - `<store>/.tmp-<pid>-.../` is the folder an install unpacks into before it is renamed.
//!
//! An inert store (`GAMEBAR_INERT=1` at the caller) fetches nothing, takes no lock and writes no
//! file; it still finds what is there.

use std::collections::hash_map::RandomState;
use std::fs;
use std::hash::{BuildHasher, Hasher};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

pub use super::lock::LOCK_STALE_MS;
use super::lock::{LOCK_FILE, Lock, write_atomic};
use super::{Package, fetch, unpack};

/// How long a failed install is held back.
pub const RETRY_MS: i64 = 10 * 60 * 1000;

/// A failed install's marker while it holds: retry from `until` (ms since the epoch).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Retry {
    pub until: i64,
    pub reason: String,
}

/// What made an install fail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    /// The download: the network, TLS, the server's answer, the size cap.
    Fetch,
    /// The download is whole but does not have the package's SHA-256.
    Integrity,
    /// The verified archive holds something the store does not take.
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

/// The package store in one folder.
#[derive(Debug)]
pub struct Store {
    dir: PathBuf,
    inert: bool,
}

impl Store {
    /// The store in `dir`. An `inert` store fetches nothing, takes no lock and writes no file.
    pub fn new(dir: impl Into<PathBuf>, inert: bool) -> Store {
        Store {
            dir: dir.into(),
            inert,
        }
    }

    /// The store's folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The folder of `package`, when it is installed.
    pub fn installed_root(&self, package: &Package) -> Option<PathBuf> {
        let dir = self.dir.join(package.key());
        dir.is_dir().then_some(dir)
    }

    /// The retry marker of `package` while it holds at `now`.
    pub fn retry_state(&self, package: &Package, now: i64) -> Option<Retry> {
        let marker = read_json(&self.retry_path(package))?;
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

    /// Installs `package` unless it is there already. `now` (ms since the epoch) stamps the lock
    /// and the retry marker; `ignore_retry` installs even while an earlier failure holds the retry
    /// back (an install the user asked for).
    pub fn install(&self, package: &Package, now: i64, ignore_retry: bool) -> Install {
        if self.inert {
            return Install::Inert;
        }
        if let Some(root) = self.installed_root(package) {
            return Install::Present(root);
        }
        if !ignore_retry && let Some(retry) = self.retry_state(package, now) {
            return Install::Retry(retry);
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
        if let Some(root) = self.installed_root(package) {
            return Install::Present(root);
        }
        if !ignore_retry && let Some(retry) = self.retry_state(package, now) {
            return Install::Retry(retry);
        }
        self.install_locked(package, now)
    }

    /// Fetches, verifies and unpacks `package` into a fresh folder of the store, which becomes
    /// `<name>@<version>`. The caller holds the lock.
    fn install_locked(&self, package: &Package, now: i64) -> Install {
        let tmp = self.dir.join(format!(
            ".tmp-{}-{:016x}",
            std::process::id(),
            RandomState::new().build_hasher().finish()
        ));
        let target = self.dir.join(package.key());
        let outcome = fetch_into(package, &tmp).and_then(|()| match fs::rename(&tmp, &target) {
            Ok(()) => Ok(Install::Installed(target.clone())),
            // Another process stored it first.
            Err(_) if target.is_dir() => Ok(Install::Present(target.clone())),
            Err(e) => Err(Failure {
                kind: FailureKind::Store,
                reason: e.to_string(),
            }),
        });
        // Gone already when the fetch failed before creating it.
        let _ = fs::remove_dir_all(&tmp);
        match outcome {
            Ok(done) => {
                let _ = fs::remove_file(self.retry_path(package));
                done
            }
            Err(failure) => {
                let marker = json!({ "until": now + RETRY_MS, "reason": failure.reason });
                // A store that cannot be written keeps no marker; the failure stands.
                let _ = write_atomic(&self.retry_path(package), &marker.to_string());
                Install::Failed(failure)
            }
        }
    }

    fn retry_path(&self, package: &Package) -> PathBuf {
        self.dir.join(format!("{}.retry", package.key()))
    }
}

/// Downloads `package`'s archive, checks the whole file against its SHA-256, and only then unpacks
/// it into the new folder `dest`.
fn fetch_into(package: &Package, dest: &Path) -> Result<(), Failure> {
    let fail = |kind, reason: String| Failure { kind, reason };
    let bytes = fetch::download(&package.url).map_err(|r| fail(FailureKind::Fetch, r))?;
    if fetch::sha256_of(&bytes) != package.sha256 {
        return Err(fail(
            FailureKind::Integrity,
            "its SHA-256 is not the expected one".to_owned(),
        ));
    }
    fs::create_dir(dest).map_err(|e| fail(FailureKind::Store, e.to_string()))?;
    match unpack::unpack(&bytes, dest) {
        Ok(0) => Err(fail(FailureKind::Unpack, "it holds no files".to_owned())),
        Ok(_) => Ok(()),
        Err(reason) => Err(fail(FailureKind::Unpack, reason)),
    }
}

/// The JSON value in the file at `path`, when it reads and parses.
pub(crate) fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}
