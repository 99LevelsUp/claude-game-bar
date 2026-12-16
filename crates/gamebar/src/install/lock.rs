//! The install lock: one writer of an install's record and settings at a time (`install`, the
//! updater, npm promotion), across processes.
//!
//! It is an operating-system lock on a file that is never deleted, so it ends with the process
//! that holds it and two writers can never both take it, however long one of them pauses.

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The lock file inside an install directory.
pub const LOCK_FILE: &str = "install.lock";

const RETRY: Duration = Duration::from_millis(10);

/// The install lock, held until dropped.
#[derive(Debug)]
pub struct InstallLock {
    _file: File,
    install_dir: PathBuf,
}

impl InstallLock {
    /// Takes the lock of `install_dir`, waiting up to `wait` while another writer holds it.
    /// [`io::ErrorKind::TimedOut`] when it is still held after that.
    pub fn acquire(install_dir: &Path, wait: Duration) -> io::Result<InstallLock> {
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        // The guarded directory is kept absolute, so a later change of the working directory
        // cannot point the lock's holder at another install.
        let install_dir = std::path::absolute(install_dir)?;
        let file = options.open(install_dir.join(LOCK_FILE))?;
        let until = Instant::now() + wait;
        loop {
            match file.try_lock() {
                Ok(()) => {
                    return Ok(InstallLock {
                        _file: file,
                        install_dir,
                    });
                }
                Err(TryLockError::WouldBlock) => {
                    if Instant::now() >= until {
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "another writer holds the install lock",
                        ));
                    }
                    std::thread::sleep(RETRY);
                }
                Err(TryLockError::Error(e)) => return Err(e),
            }
        }
    }

    /// The install directory this lock guards.
    pub fn install_dir(&self) -> &Path {
        &self.install_dir
    }
}
