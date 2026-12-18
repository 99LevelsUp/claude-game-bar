//! Who a process runs as, and on Windows the owner-only security descriptors and the access lists
//! read back from files and pipes. The IPC endpoint, the private folders and the reaper all ask.

use std::io;

#[cfg(windows)]
pub mod windows;

/// The operating-system user a process runs as: the user SID's bytes on Windows, the uid's bytes
/// elsewhere.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserId(pub Vec<u8>);

/// The user of `uid`.
#[cfg(unix)]
pub fn uid_bytes(uid: u32) -> UserId {
    UserId(uid.to_le_bytes().to_vec())
}

/// The user this process runs as.
pub fn current_user() -> io::Result<UserId> {
    #[cfg(unix)]
    {
        // SAFETY: geteuid cannot fail.
        Ok(uid_bytes(unsafe { libc::geteuid() }))
    }
    #[cfg(windows)]
    {
        windows::current_user()
    }
}
