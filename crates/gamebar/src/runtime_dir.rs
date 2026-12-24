//! The runtime directory: where the account's shared rate file and its lock live, made and
//! checked before a process reads or locks anything there.

use std::io;
use std::path::Path;

/// Makes the runtime directory when it is missing and checks it. On Unix it must be a private
/// directory of this user (`ensure_private_dir`). On Windows a missing directory is created with
/// an access list that grants only this user, and one that exists must be a directory; its access
/// list is not checked, as the default, the user's temp directory, also grants the system and the
/// administrators.
pub fn ensure_runtime_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        ensure_private_dir(dir)
    }
    #[cfg(windows)]
    {
        if !dir.exists() {
            if let Some(parent) = dir.parent() {
                std::fs::create_dir_all(parent)?;
            }
            match crate::install::private_dir::create_owner_only(dir) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        if !std::fs::metadata(dir)?.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "the runtime directory is not a directory",
            ));
        }
        Ok(())
    }
}

/// Creates the runtime directory (0700) when it is missing, then accepts it only when it is a
/// real directory of this user that no one else can enter.
#[cfg(unix)]
pub fn ensure_private_dir(dir: &Path) -> io::Result<()> {
    use std::fs::DirBuilder;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};

    if !dir.exists() {
        match DirBuilder::new().mode(0o700).create(dir) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    // SAFETY: geteuid cannot fail.
    let euid = unsafe { libc::geteuid() };
    let private = crate::fsx::real_dir(dir)?
        .is_some_and(|meta| meta.uid() == euid && meta.mode() & 0o077 == 0);
    if !private {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the runtime directory is not a private directory of this user",
        ));
    }
    Ok(())
}
