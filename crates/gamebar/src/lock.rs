//! The file lock: one holder of a lock file at a time, across processes.
//!
//! It is an operating-system lock on a file that stays, so it ends with the process that holds it
//! and two holders can never both take it, however long one of them pauses. Only the locks of
//! measurements unused for a day are deleted; [`crate::lease::sweep`] says what that can cost. The
//! lock file is separate from the data it guards, so readers of that data never meet the lock.
//!
//! On Unix the lock belongs to the open file, and a child the process spawns while it holds the
//! lock shares that file from its fork until its exec. So the drop unlocks the file: closing it
//! would leave the lock to the child for that long.

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

const RETRY: Duration = Duration::from_millis(10);

/// A held file lock, released when dropped.
#[derive(Debug)]
pub struct FileLock {
    file: File,
}

impl FileLock {
    /// Takes the lock on the file at `path`, creating it owner-only when it is missing, and waits
    /// up to `wait` while another holder has it. [`io::ErrorKind::TimedOut`] when it is still held
    /// after that.
    pub fn acquire(path: &Path, wait: Duration) -> io::Result<FileLock> {
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options.open(path)?;
        let until = Instant::now() + wait;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(FileLock { file }),
                Err(TryLockError::WouldBlock) => {
                    if Instant::now() >= until {
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            format!("another process holds the lock {}", path.display()),
                        ));
                    }
                    std::thread::sleep(RETRY);
                }
                Err(TryLockError::Error(e)) => return Err(e),
            }
        }
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        // Closing the file releases the lock too, if later.
        let _ = self.file.unlock();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dropped_lock_is_free_though_a_child_still_shares_its_file() {
        let dir = tempfile::Builder::new()
            .prefix("gamebar-lock-test-")
            .tempdir()
            .unwrap();
        let path = dir.path().join("x.lock");
        let lock = FileLock::acquire(&path, Duration::ZERO).unwrap();
        let _shared = lock.file.try_clone().unwrap();
        drop(lock);
        FileLock::acquire(&path, Duration::ZERO).unwrap();
    }
}
