//! The runtime directory: where the account's shared rate file and its lock live, made and
//! checked before a process reads or locks anything there.

use std::io;
use std::path::Path;

/// Makes the runtime directory when it is missing: owner-only on Unix (`ensure_private_dir`), a
/// plain directory on Windows.
pub fn ensure_runtime_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        ensure_private_dir(dir)
    }
    #[cfg(windows)]
    {
        std::fs::create_dir_all(dir)
    }
}

/// Creates the runtime directory (0700) when it is missing, then accepts it only when it is a
/// real directory of this user that no one else can enter.
#[cfg(unix)]
pub fn ensure_private_dir(dir: &Path) -> io::Result<()> {
    use std::fs::{self, DirBuilder};
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};

    if !dir.exists() {
        match DirBuilder::new().mode(0o700).create(dir) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    let meta = fs::symlink_metadata(dir)?;
    // SAFETY: geteuid cannot fail.
    let euid = unsafe { libc::geteuid() };
    if !meta.file_type().is_dir() || meta.uid() != euid || meta.mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the runtime directory is not a private directory of this user",
        ));
    }
    Ok(())
}
