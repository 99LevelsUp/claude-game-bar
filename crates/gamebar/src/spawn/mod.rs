//! Detached start of the daemon, its start throttle and its priority.
//!
//! The daemon is started without any handle of the starting process: an inherited stdout would
//! keep Claude Code waiting for the tick's output to end for as long as the daemon lives. Starts
//! are throttled by a claim file, one per throttle window for all ticks together, the way 3.x's
//! `claimRestart` (`src/platform/supervise.js`) does it.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as imp;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as imp;

/// Starts `exe` with `args` in `cwd`, detached from the caller: no inherited handles, no console,
/// its own process group (Windows) or session (Unix), and out of the caller's job where the job
/// allows it. Returns the new process id. Never waits for the process.
pub fn spawn_detached(exe: &Path, args: &[&str], cwd: &Path) -> io::Result<u32> {
    imp::spawn_detached(exe, args, cwd)
}

/// [`spawn_detached`] for a starter that exits at once, so the new process outlives it as an
/// orphan. On Windows the new process also gets a handle to its starter that it keeps for life:
/// a process id is not reused while a handle to its process is open, so the orphan's parent id
/// never comes to name another process, and a kill that walks a process tree by parent id never
/// reaches the orphan through a reused id. On Unix the orphan is reparented and nothing more is
/// needed.
pub fn spawn_orphan(exe: &Path, args: &[&str], cwd: &Path) -> io::Result<u32> {
    imp::spawn_orphan(exe, args, cwd)
}

/// Lowers the calling process to below-normal priority (Windows) or nice +10 (Unix), so the bar
/// yields to the work the machine is for.
pub fn lower_priority() -> io::Result<()> {
    imp::lower_priority()
}

/// A lock older than this was left by a claimant that died; it is removed for the next one.
const LOCK_STALE: Duration = Duration::from_secs(2);

/// Milliseconds since the Unix epoch.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Claims a daemon start at `now_ms`: true for exactly one caller per `throttle` window.
///
/// The claim file holds `{"claimedAt": <ms>}`. It is created exclusively; once it exists it is
/// only replaced (temp file and rename) under a short exclusive lock, so an exclusive create and
/// a replacement can never both win. A claim within the window on either side of `now_ms` is
/// fresh (a concurrent caller may have read its clock a little earlier); only a claim further
/// ahead (the clock was set back) or further behind is free.
pub fn claim_start(file: &Path, now_ms: u64, throttle: Duration) -> io::Result<bool> {
    if create_claim(file, now_ms)? {
        return Ok(true);
    }
    let lock = lock_path(file);
    match OpenOptions::new().write(true).create_new(true).open(&lock) {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            let stale = fs::metadata(&lock)
                .and_then(|m| m.modified())
                .is_ok_and(|t| t.elapsed().is_ok_and(|age| age > LOCK_STALE));
            if stale {
                let _ = fs::remove_file(&lock);
            }
            return Ok(false);
        }
        Err(e) => return Err(e),
    }
    let result = (|| {
        let claimed_at = match read_claim(file) {
            None => return create_claim(file, now_ms),
            Some(c) => c,
        };
        let throttle_ms = throttle.as_millis() as u64;
        if claimed_at > 0 && claimed_at.abs_diff(now_ms) < throttle_ms {
            return Ok(false);
        }
        replace_claim(file, now_ms)?;
        Ok(true)
    })();
    let _ = fs::remove_file(&lock);
    result
}

fn lock_path(file: &Path) -> PathBuf {
    let mut s = file.as_os_str().to_owned();
    s.push(".lock");
    PathBuf::from(s)
}

fn claim_text(now_ms: u64) -> String {
    format!("{{\"claimedAt\":{now_ms}}}")
}

fn create_claim(file: &Path, now_ms: u64) -> io::Result<bool> {
    match OpenOptions::new().write(true).create_new(true).open(file) {
        Ok(mut f) => {
            f.write_all(claim_text(now_ms).as_bytes())?;
            Ok(true)
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e),
    }
}

/// The claim's time; a half-written file (an exclusive create writes after it opens) falls back
/// to the file's modification time. `None` when the file is gone.
fn read_claim(file: &Path) -> Option<u64> {
    let text = match fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
        Err(_) => String::new(),
    };
    if let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(&text) {
        return Some(map.get("claimedAt").and_then(|v| v.as_u64()).unwrap_or(0));
    }
    let modified = fs::metadata(file).and_then(|m| m.modified()).ok()?;
    Some(
        modified
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64),
    )
}

fn replace_claim(file: &Path, now_ms: u64) -> io::Result<()> {
    crate::assets::write_atomic(file, &claim_text(now_ms))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "gamebar-spawn-test-{tag}-{}-{}",
            std::process::id(),
            now_ms()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn one_claim_per_window() {
        let dir = temp_dir("window");
        let file = dir.join("claim");
        let w = Duration::from_secs(15);
        assert!(claim_start(&file, 100_000, w).unwrap());
        assert!(!claim_start(&file, 101_000, w).unwrap());
        assert!(!claim_start(&file, 99_000, w).unwrap());
        assert!(claim_start(&file, 116_000, w).unwrap());
        assert!(!claim_start(&file, 117_000, w).unwrap());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_held_lock_refuses_and_a_stale_one_is_cleared() {
        let dir = temp_dir("lock");
        let file = dir.join("claim");
        let w = Duration::from_secs(15);
        assert!(claim_start(&file, 100_000, w).unwrap());
        fs::write(lock_path(&file), "").unwrap();
        assert!(!claim_start(&file, 200_000, w).unwrap());
        assert!(lock_path(&file).exists());

        let old = SystemTime::now() - LOCK_STALE - Duration::from_secs(1);
        fs::File::options()
            .write(true)
            .open(lock_path(&file))
            .unwrap()
            .set_modified(old)
            .unwrap();
        assert!(!claim_start(&file, 300_000, w).unwrap());
        assert!(!lock_path(&file).exists());
        assert!(claim_start(&file, 300_000, w).unwrap());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_half_written_claim_counts_from_its_modification_time() {
        let dir = temp_dir("half");
        let file = dir.join("claim");
        fs::write(&file, "{\"claimedAt\":").unwrap();
        assert!(!claim_start(&file, now_ms(), Duration::from_secs(15)).unwrap());
        fs::remove_dir_all(&dir).unwrap();
    }
}
