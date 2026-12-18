//! The install lock: one writer of an install's record and settings at a time (`install`, the
//! updater, npm promotion), across processes. It is the [`FileLock`] on the install's lock file.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::lock::FileLock;

/// The lock file inside an install directory.
pub const LOCK_FILE: &str = "install.lock";

/// The install lock, held until dropped.
#[derive(Debug)]
pub struct InstallLock {
    _lock: FileLock,
    install_dir: PathBuf,
}

impl InstallLock {
    /// Takes the lock of `install_dir`, waiting up to `wait` while another writer holds it.
    /// [`io::ErrorKind::TimedOut`] when it is still held after that.
    pub fn acquire(install_dir: &Path, wait: Duration) -> io::Result<InstallLock> {
        // The guarded directory is kept absolute, so a later change of the working directory
        // cannot point the lock's holder at another install.
        let install_dir = std::path::absolute(install_dir)?;
        let lock = FileLock::acquire(&install_dir.join(LOCK_FILE), wait)?;
        Ok(InstallLock {
            _lock: lock,
            install_dir,
        })
    }

    /// The install directory this lock guards.
    pub fn install_dir(&self) -> &Path {
        &self.install_dir
    }
}
