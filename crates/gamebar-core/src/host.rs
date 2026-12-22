//! Everything a render reads from or writes to the outside world goes through a [`Host`].
//!
//! The core does no I/O of its own. The binary supplies a host over the real machine; a replay
//! supplies one over a recorded case, so the same render runs on recorded inputs exactly as it
//! ran live.

use std::sync::Arc;

use serde_json::Value;

use crate::paths::{Paths, Platform};

/// What a file system call failed with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FsError {
    /// No such file or directory (ENOENT).
    NotFound,
    /// Any other failure, with its message.
    Other(String),
}

impl std::fmt::Display for FsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FsError::NotFound => f.write_str("ENOENT: no such file or directory"),
            FsError::Other(m) => f.write_str(m),
        }
    }
}

/// What `stat` reports about a path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FileStat {
    pub is_dir: bool,
    pub size: u64,
    /// Modification time in milliseconds since the epoch.
    pub mtime_ms: f64,
}

/// A directory entry: its name and whether it is a directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntry {
    pub name: String,
    pub is_dir: bool,
}

/// What a [`SharedUpdate`] makes of a shared file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Updated {
    /// The file's new bytes.
    Write(Vec<u8>),
    /// The file needs no change, or must not be written.
    Same,
    /// The file cannot be judged now: apply the update again later.
    Later,
}

/// How one render changes a shared file. See [`Host::update_shared`].
pub trait SharedUpdate: Send + Sync {
    /// The change to the file's bytes as read (None when it does not exist). `may_replace`: a file
    /// that does not parse has been so for long enough to be replaced.
    fn apply(&self, current: Option<&[u8]>, may_replace: bool) -> Updated;
}

/// The outside world of one render.
pub trait Host {
    /// The path rules of the platform the render runs for.
    fn paths(&self) -> &Paths;

    fn platform(&self) -> Platform {
        self.paths().platform
    }

    /// The local time's offset from UTC in seconds at the render's `now` (east positive).
    fn utc_offset(&self) -> i64;

    /// An environment variable of the session, or None when it is not set.
    fn env(&self, key: &str) -> Option<String>;

    /// The runtime directory when `GAMEBAR_RUNTIME_DIR` is not set: the temp directory on
    /// Windows; on Linux a private per-user directory (`$XDG_RUNTIME_DIR/gamebar` when it is
    /// absolute and missing or owned by this user, else `/tmp/gamebar-<uid>`).
    fn default_runtime_dir(&mut self) -> String;

    /// The user's home directory.
    fn home_dir(&self) -> String;

    /// The recorded value of the outside read `name` when the render replays a recorded case,
    /// else None (the read is made live). A replayed read that was recorded as failing returns
    /// its error.
    fn replayed(&mut self, name: &str) -> Option<Result<Value, String>>;

    /// A read of something outside the bar's own directories, made live: the binary answers
    /// it (the transcript, `.claude.json`, the machine's memory and CPU, ...). `args` names what
    /// to read. A host that cannot answer returns an error.
    fn live(&mut self, name: &str, args: &Value) -> Result<Value, String>;

    fn read(&mut self, path: &str) -> Result<Vec<u8>, FsError>;
    /// Writes a whole file; a reader never sees it half written.
    fn write(&mut self, path: &str, bytes: &[u8]) -> Result<(), FsError>;
    fn remove(&mut self, path: &str) -> Result<(), FsError>;
    fn rename(&mut self, from: &str, to: &str) -> Result<(), FsError>;
    fn stat(&mut self, path: &str) -> Result<FileStat, FsError>;
    fn read_dir(&mut self, path: &str) -> Result<Vec<DirEntry>, FsError>;
    /// Creates a directory and its missing parents.
    fn mkdir_all(&mut self, path: &str) -> Result<(), FsError>;

    /// The file's text, or the error; each invalid part of the UTF-8 becomes U+FFFD.
    fn read_text(&mut self, path: &str) -> Result<String, FsError> {
        self.read(path)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
    }

    /// The last `most` bytes of a file, or all of a shorter one.
    fn read_tail(&mut self, path: &str, most: usize) -> Result<Vec<u8>, FsError> {
        let mut bytes = self.read(path)?;
        bytes.drain(..bytes.len().saturating_sub(most));
        Ok(bytes)
    }

    fn exists(&mut self, path: &str) -> bool {
        self.stat(path).is_ok()
    }

    /// A shared file as this process sees it: its bytes with the updates applied that the host has
    /// taken over ([`Host::update_shared`]) and not written yet.
    fn read_shared(&mut self, path: &str) -> Result<Vec<u8>, FsError> {
        self.read(path)
    }

    /// Updates a file that other processes update too. A host whose files other processes share
    /// takes the update over and applies it later, to a fresh read under one cross-process lock,
    /// so no other process's update is lost and the render waits for neither the lock nor the
    /// disk; this default, for a host no other process writes to, applies it at once. An error
    /// means the update is dropped.
    fn update_shared(&mut self, path: &str, update: Arc<dyn SharedUpdate>) -> Result<(), FsError> {
        update_now(self, path, update.as_ref())
    }
}

/// Applies `update` to the file at `path` at once, without a lock.
pub fn update_now<H: Host + ?Sized>(
    host: &mut H,
    path: &str,
    update: &dyn SharedUpdate,
) -> Result<(), FsError> {
    let current = match host.read(path) {
        Ok(bytes) => Some(bytes),
        Err(FsError::NotFound) => None,
        Err(e) => return Err(e),
    };
    match update.apply(current.as_deref(), false) {
        Updated::Write(bytes) => host.write(path, &bytes),
        Updated::Same | Updated::Later => Ok(()),
    }
}

/// An outside read: the recorded value when replaying, else `live`.
pub fn observe<H: Host + ?Sized>(
    host: &mut H,
    name: &str,
    live: impl FnOnce(&mut H) -> Result<Value, String>,
) -> Result<Value, String> {
    if let Some(r) = host.replayed(name) {
        return r;
    }
    live(host)
}

/// `envGet(key)`: the setting `GAMEBAR_<key>`. Names from before 1.0.0 are not read.
pub fn env_get<H: Host + ?Sized>(host: &H, key: &str) -> Option<String> {
    host.env(&format!("GAMEBAR_{key}"))
}
