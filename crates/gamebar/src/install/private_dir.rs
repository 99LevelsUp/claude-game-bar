//! Private folders: created so that only this user can change them, and checked before a version
//! switch trusts what is inside.

use std::fs;
use std::io;
use std::path::Path;

/// Creates `dir` owner-only when it is missing (its parent must exist), then checks it with
/// [`check_owner_only`].
pub fn ensure_owner_only(dir: &Path) -> io::Result<()> {
    match create_owner_only(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    check_owner_only(dir)
}

#[cfg(unix)]
fn create_owner_only(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new().mode(0o700).create(dir)
}

/// Accepts `dir` only when it is a real directory (not a link) owned by this user that no one
/// else may write to.
#[cfg(unix)]
pub fn check_owner_only(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::symlink_metadata(dir)?;
    // SAFETY: geteuid cannot fail.
    let euid = unsafe { libc::geteuid() };
    if !meta.file_type().is_dir() || meta.uid() != euid || meta.mode() & 0o022 != 0 {
        return Err(not_owner_only());
    }
    Ok(())
}

#[cfg(windows)]
fn wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// Creates `dir` with an access list that grants only this user (its parent must exist).
#[cfg(windows)]
pub(crate) fn create_owner_only(dir: &Path) -> io::Result<()> {
    use windows_sys::Win32::Security::{CONTAINER_INHERIT_ACE, OBJECT_INHERIT_ACE};
    use windows_sys::Win32::Storage::FileSystem::{CreateDirectoryW, FILE_ALL_ACCESS};

    let me = crate::owner::windows::current_user()?;
    let sec = crate::owner::windows::OwnerOnly::with(
        &me,
        FILE_ALL_ACCESS,
        CONTAINER_INHERIT_ACE | OBJECT_INHERIT_ACE,
    )?;
    let attrs = sec.attributes();
    let wide = wide(dir);
    // SAFETY: `wide` is NUL-terminated and `attrs` points into `sec`, alive for the call.
    if unsafe { CreateDirectoryW(wide.as_ptr(), &attrs) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Accepts `dir` only when it is a real directory (not a link or junction) owned by this user
/// whose access list lets no one else write, delete or change permissions.
#[cfg(windows)]
pub fn check_owner_only(dir: &Path) -> io::Result<()> {
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::{GENERIC_ALL, GENERIC_WRITE, LocalFree};
    use windows_sys::Win32::Security::Authorization::{GetNamedSecurityInfoW, SE_FILE_OBJECT};
    use windows_sys::Win32::Security::{
        ACL, DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_APPEND_DATA, FILE_DELETE_CHILD, FILE_WRITE_ATTRIBUTES, FILE_WRITE_DATA,
        FILE_WRITE_EA, WRITE_DAC, WRITE_OWNER,
    };

    const WRITE_RIGHTS: u32 = FILE_WRITE_DATA
        | FILE_APPEND_DATA
        | FILE_WRITE_EA
        | FILE_WRITE_ATTRIBUTES
        | FILE_DELETE_CHILD
        | DELETE
        | WRITE_DAC
        | WRITE_OWNER
        | GENERIC_WRITE
        | GENERIC_ALL;

    let meta = fs::symlink_metadata(dir)?;
    if !meta.file_type().is_dir() || meta.file_type().is_symlink() {
        return Err(not_owner_only());
    }
    let wide = wide(dir);
    let mut owner: PSID = null_mut();
    let mut dacl: *mut ACL = null_mut();
    let mut sd: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: `wide` is NUL-terminated; the out pointers receive pointers into `sd`, freed below.
    let rc = unsafe {
        GetNamedSecurityInfoW(
            wide.as_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            &mut dacl,
            null_mut(),
            &mut sd,
        )
    };
    if rc != 0 {
        return Err(io::Error::from_raw_os_error(rc as i32));
    }
    // SAFETY: `owner` and `dacl` point into `sd`, valid until LocalFree below.
    let access = unsafe { crate::owner::windows::access_from(owner, dacl) };
    // SAFETY: `sd` was allocated by GetNamedSecurityInfoW.
    unsafe { LocalFree(sd) };
    let access = access?;
    let me = crate::owner::windows::current_user()?;
    let others_write = access
        .entries
        .iter()
        .any(|e| e.allowed && e.user != me && e.mask & WRITE_RIGHTS != 0);
    if access.owner != me || access.null_dacl || others_write {
        return Err(not_owner_only());
    }
    Ok(())
}

fn not_owner_only() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "the folder is not a private folder of this user",
    )
}
