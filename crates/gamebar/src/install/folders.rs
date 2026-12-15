//! Version folders: named for the binary they hold, created owner-only, never overwritten, kept
//! while anything may still run them.
//!
//! A folder is named `<version>-<10 hex digits of SHA-256 over the binary>`, so a rebuilt binary
//! of the same version gets a folder of its own. Every tick and hook refreshes a last-used stamp
//! in the folder it runs from; a folder is removed only when nothing in the install's record names
//! it and its stamp is older than [`RETIRE_AFTER`].

use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io;
use std::path::Path;
use std::time::{Duration, SystemTime};

use sha2::{Digest, Sha256};

use crate::identity::BIN_DIR;

/// The stamp file inside a version folder; its modification time is the folder's last use.
pub const STAMP_FILE: &str = "last-used";

/// A stamp younger than this is left alone, so most runs pay one `stat` and no write.
pub const STAMP_REFRESH: Duration = Duration::from_secs(6 * 60 * 60);

/// A folder nothing names and nothing has run for this long is removed.
pub const RETIRE_AFTER: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// The folder name for `binary` of `version`.
pub fn folder_name(version: &str, binary: &[u8]) -> String {
    let mut hash = gamebar_core::js::hex_lower(&Sha256::digest(binary));
    hash.truncate(10);
    format!("{version}-{hash}")
}

/// Refreshes the folder's last-used stamp when it is missing or older than [`STAMP_REFRESH`];
/// true when it wrote.
pub fn touch_stamp(folder: &Path, now: SystemTime) -> io::Result<bool> {
    let stamp = folder.join(STAMP_FILE);
    if let Ok(t) = fs::metadata(&stamp).and_then(|m| m.modified()) {
        // A stamp from the future (a clock set back) counts as fresh.
        if now
            .duration_since(t)
            .map_or(true, |age| age < STAMP_REFRESH)
        {
            return Ok(false);
        }
    }
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&stamp)?;
    file.set_modified(now)?;
    Ok(true)
}

/// One spelling of a folder name for comparing: Windows file names ignore case.
pub fn fold(name: &str) -> String {
    if cfg!(windows) {
        name.to_lowercase()
    } else {
        name.to_string()
    }
}

/// Removes the version folders of `install_dir` that `keep` does not name (folded with
/// [`fold`]) and that nothing has used for [`RETIRE_AFTER`] at `now`. Looks only inside the
/// install's own `bin` folder and never follows a link out of it. Returns the removed names; a
/// folder that cannot be removed (a binary in it still runs) stays for the next pass.
pub fn collect_garbage(
    install_dir: &Path,
    keep: &HashSet<String>,
    now: SystemTime,
) -> io::Result<Vec<String>> {
    let bin = install_dir.join(BIN_DIR);
    let mut removed = Vec::new();
    for entry in fs::read_dir(&bin)? {
        let entry = entry?;
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if keep.contains(&fold(&name)) || !entry.file_type()?.is_dir() {
            continue;
        }
        let path = entry.path();
        let last_used = fs::metadata(path.join(STAMP_FILE))
            .and_then(|m| m.modified())
            .or_else(|_| entry.metadata().and_then(|m| m.modified()));
        let Ok(last_used) = last_used else {
            continue;
        };
        if now
            .duration_since(last_used)
            .is_ok_and(|age| age > RETIRE_AFTER)
            && fs::remove_dir_all(&path).is_ok()
        {
            removed.push(name);
        }
    }
    Ok(removed)
}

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
fn create_owner_only(dir: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Security::{CONTAINER_INHERIT_ACE, OBJECT_INHERIT_ACE};
    use windows_sys::Win32::Storage::FileSystem::{CreateDirectoryW, FILE_ALL_ACCESS};

    let me = crate::ipc::windows::current_user()?;
    let sec = crate::ipc::windows::OwnerOnly::with(
        &me,
        FILE_ALL_ACCESS,
        CONTAINER_INHERIT_ACE | OBJECT_INHERIT_ACE,
    )?;
    let attrs = sec.attributes();
    let wide: Vec<u16> = dir
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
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
    use std::os::windows::ffi::OsStrExt;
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
    let wide: Vec<u16> = dir
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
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
    let access = unsafe { crate::ipc::windows::access_from(owner, dacl) };
    // SAFETY: `sd` was allocated by GetNamedSecurityInfoW.
    unsafe { LocalFree(sd) };
    let access = access?;
    let me = crate::ipc::windows::current_user()?;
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
