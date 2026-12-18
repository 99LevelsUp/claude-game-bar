//! Everything a render reads from or writes to the outside world goes through a [`Host`].
//!
//! The core does no I/O of its own. The binary supplies a host over the real machine; a replay
//! supplies one over a recorded case, so the same render runs on recorded inputs exactly as it
//! ran live.

use crate::js::Value;
use crate::path::{Paths, Platform};

/// What a file system call failed with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FsError {
    /// No such file or directory (Node's ENOENT).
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

/// How a shared file changes: its bytes as read (None when it does not exist) to the bytes to write
/// (None: nothing to write). See [`Host::update_shared`].
pub type SharedUpdate<'a> = dyn FnMut(Option<&[u8]>) -> Option<Vec<u8>> + 'a;

/// The outside world of one render.
pub trait Host {
    /// Node's `path` for the platform the render runs for.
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

    /// The file's text, or the error; invalid UTF-8 is replaced as Node's `readFileSync(f, "utf8")`
    /// replaces it.
    fn read_text(&mut self, path: &str) -> Result<String, FsError> {
        self.read(path)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
    }

    fn exists(&mut self, path: &str) -> bool {
        self.stat(path).is_ok()
    }

    /// Updates a file that other processes update too: reads it, calls `update` with its bytes
    /// (None when it does not exist) and writes what `update` returns (None: nothing to write).
    /// A host whose files other processes share holds one cross-process lock across the three,
    /// so no other process's update is lost in between; this default, for a host no other process
    /// writes to, takes none. `update` runs on a fresh read, or not at all when the host gives up
    /// (the lock was held too long): an error means nothing was written.
    fn update_shared(&mut self, path: &str, update: &mut SharedUpdate<'_>) -> Result<(), FsError> {
        read_update_write(self, path, update)
    }
}

/// The read, update and write of [`Host::update_shared`], without a lock; a host that locks calls
/// it while it holds the lock.
pub fn read_update_write<H: Host + ?Sized>(
    host: &mut H,
    path: &str,
    update: &mut SharedUpdate<'_>,
) -> Result<(), FsError> {
    let current = match host.read(path) {
        Ok(bytes) => Some(bytes),
        Err(FsError::NotFound) => None,
        Err(e) => return Err(e),
    };
    match update(current.as_deref()) {
        Some(bytes) => host.write(path, &bytes),
        None => Ok(()),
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
