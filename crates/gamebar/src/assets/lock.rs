//! The store's lock file and the process checks it rests on: `<store>/install.lock` (`{pid, time}`)
//! names the process installing or cleaning up, and is taken over when that process is gone or
//! after [`LOCK_STALE_MS`].

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::{Value, json};

use super::store::read_json;

/// When the store's lock counts as abandoned even though its process lives.
pub const LOCK_STALE_MS: i64 = 10 * 60 * 1000;
pub(super) const LOCK_FILE: &str = "install.lock";

/// Writes `text` to `file` through a temporary file beside it, as 3.x's `writeAtomic`.
pub(crate) fn write_atomic(file: &Path, text: &str) -> io::Result<()> {
    write_atomic_bytes(file, text.as_bytes())
}

/// [`write_atomic`] for bytes. The temporary file is named for this process (`<file>.<pid>.tmp`,
/// the name 3.x's sweep recognises), so writers on several threads take turns: two at once would
/// share it and one could publish the other's half-written bytes.
pub(crate) fn write_atomic_bytes(file: &Path, bytes: &[u8]) -> io::Result<()> {
    static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _turn = WRITING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let tmp = PathBuf::from(tmp);
    let result = fs::write(&tmp, bytes).and_then(|()| fs::rename(&tmp, file));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// The store's lock, held by this process until dropped.
pub(super) struct Lock {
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
    pub(super) fn claim(path: PathBuf, now: i64) -> Option<Lock> {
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
    if let Some(v) = read_json(path) {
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
pub(crate) fn alive(pid: u32) -> bool {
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
    fn this_process_is_alive_and_pid_zero_is_not() {
        assert!(alive(std::process::id()));
        assert!(!alive(0));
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
