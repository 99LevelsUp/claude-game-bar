//! The install record, the install lock and the version folders. Every test works in its own
//! temporary user directory and never touches a real settings file or install.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use gamebar::identity::{self, BIN_DIR};
use gamebar::install::{self, Record};

/// An install directory with its `bin` folder and the named version folders, all owner-only.
fn new_install(user: &Path, id: &str, folders: &[&str]) -> PathBuf {
    let installs = user.join(identity::INSTALLS_DIR);
    install::ensure_owner_only(&installs).unwrap();
    let dir = identity::install_dir(user, id);
    install::ensure_owner_only(&dir).unwrap();
    install::ensure_owner_only(&dir.join(BIN_DIR)).unwrap();
    for f in folders {
        install::ensure_owner_only(&dir.join(BIN_DIR).join(f)).unwrap();
    }
    dir
}

fn exe_in(install_dir: &Path, folder: &str) -> PathBuf {
    install_dir
        .join(BIN_DIR)
        .join(folder)
        .join("claude-game-bar.exe")
}

#[test]
fn one_install_keeps_its_id_across_versions() {
    let user = tempfile::tempdir().unwrap();
    let dir = identity::install_dir(user.path(), "0123456789");
    let old = identity::of_exe(&exe_in(&dir, "4.0.0-aaaaaaaaaa"));
    let new = identity::of_exe(&exe_in(&dir, "4.0.1-bbbbbbbbbb"));
    assert_eq!(old.id, "0123456789");
    assert_eq!(old.id, new.id);
    assert_eq!(
        old.placed.as_ref().unwrap().install_dir,
        new.placed.as_ref().unwrap().install_dir
    );
    assert_eq!(new.placed.unwrap().folder, "4.0.1-bbbbbbbbbb");
}

#[test]
fn a_checkout_an_npm_and_a_standalone_install_stay_apart() {
    let base = tempfile::tempdir().unwrap();
    let roots = [
        base.path().join("checkout"),
        base.path()
            .join("npm")
            .join("node_modules")
            .join("claude-game-bar"),
        base.path().join("standalone"),
    ];
    let ids: Vec<String> = roots.iter().map(|r| identity::install_id(r)).collect();
    let dirs: HashSet<PathBuf> = ids
        .iter()
        .map(|id| identity::install_dir(base.path(), id))
        .collect();
    assert_eq!(ids.iter().collect::<HashSet<_>>().len(), 3);
    assert_eq!(dirs.len(), 3);
    // A binary outside any install directory takes its own folder's id.
    let built = identity::of_exe(&roots[0].join("target").join("release").join("x.exe"));
    assert!(built.placed.is_none());
    assert_eq!(
        built.id,
        identity::install_id(&roots[0].join("target").join("release"))
    );
}

#[test]
fn only_a_well_formed_install_id_places_a_binary() {
    let user = tempfile::tempdir().unwrap();
    let bad = user
        .path()
        .join(identity::INSTALLS_DIR)
        .join("not-an-id!")
        .join(BIN_DIR)
        .join("4.0.0-aaaaaaaaaa")
        .join("claude-game-bar.exe");
    let me = identity::of_exe(&bad);
    assert!(me.placed.is_none());
    assert!(identity::is_install_id(&me.id));
}

/// Lets everyone write to `dir`.
fn open_to_others(dir: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o777)).unwrap();
    }
    #[cfg(windows)]
    {
        let status = std::process::Command::new("icacls")
            .arg(dir)
            .args(["/grant", "*S-1-1-0:(W)"])
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
    }
}

#[test]
fn a_version_folder_others_may_write_to_fails_the_owner_only_check() {
    let user = tempfile::tempdir().unwrap();
    let dir = new_install(user.path(), "1b1b1b1b1b", &["v1", "v2"]);
    let target = dir.join(BIN_DIR).join("v2");
    install::check_owner_only(&target).unwrap();
    open_to_others(&target);
    let err = install::check_owner_only(&target).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
}

#[test]
fn a_record_is_read_back_and_one_that_does_not_parse_names_nothing() {
    let user = tempfile::tempdir().unwrap();
    let dir = new_install(user.path(), "2c2c2c2c2c", &["v1"]);
    assert_eq!(Record::read(&dir), Record::default());
    let record = Record {
        current: Some("v2".into()),
        previous: Some("v1".into()),
        highest: Some("4.0.0".into()),
        collected: Some(5),
    };
    record.write(&dir).unwrap();
    assert_eq!(Record::read(&dir), record);
    // The stored form, with a field this version does not know.
    let stored = r#"{ "current": "v2", "previous": "v1", "pending": "v3",
        "highest": "4.0.0", "collected": 5 }"#;
    fs::write(dir.join(install::record::RECORD_FILE), stored).unwrap();
    assert_eq!(Record::read(&dir), record);
    fs::write(dir.join(install::record::RECORD_FILE), b"{ not json").unwrap();
    assert_eq!(Record::read(&dir), Record::default());
}

/// Makes `link` a directory link to `target`: a symbolic link on Unix, a junction on Windows
/// (which needs no privilege).
fn link_dir(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
    }
}

#[test]
fn a_linked_folder_fails_the_owner_only_check() {
    let user = tempfile::tempdir().unwrap();
    let outside = user.path().join("outside");
    install::ensure_owner_only(&outside).unwrap();
    let link = user.path().join("link");
    link_dir(&outside, &link);
    let err = install::check_owner_only(&link).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
}

/// Replaces the access list of `path` with the one the SDDL string `sddl` describes.
#[cfg(windows)]
fn set_dacl(path: &Path, sddl: &str) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
    use windows_sys::Win32::Security::{
        DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, SetFileSecurityW,
    };

    let sddl: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
    let path: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: both strings are NUL-terminated; `sd` receives a LocalAlloc'd descriptor, freed
    // below.
    unsafe {
        assert_ne!(
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                1,
                &mut sd,
                std::ptr::null_mut()
            ),
            0
        );
        let set = SetFileSecurityW(path.as_ptr(), DACL_SECURITY_INFORMATION, sd);
        LocalFree(sd);
        assert_ne!(set, 0);
    }
}

/// [`set_dacl`] without the assertions, for a drop that may run while a test unwinds.
#[cfg(windows)]
fn try_set_dacl(path: &Path, sddl: &str) {
    let _ = std::panic::catch_unwind(|| set_dacl(path, sddl));
}

/// Gives the owner full access back when dropped, so the temporary folder can be removed even
/// when the test fails.
#[cfg(windows)]
struct OwnerAccessBack<'a>(&'a Path);

#[cfg(windows)]
impl Drop for OwnerAccessBack<'_> {
    fn drop(&mut self) {
        try_set_dacl(self.0, "D:P(A;OICI;FA;;;OW)");
    }
}

/// A conditional allow entry (one the check cannot evaluate) granting everyone full access must
/// fail the owner-only check, as an ordinary allow entry would.
#[cfg(windows)]
#[test]
fn a_conditional_allow_entry_fails_the_owner_only_check() {
    let user = tempfile::tempdir().unwrap();
    let dir = user.path().join("conditional");
    install::ensure_owner_only(&dir).unwrap();
    let _restore = OwnerAccessBack(&dir);
    set_dacl(&dir, "D:P(XA;;FA;;;WD;(Exists Gamebar))");
    let err = install::check_owner_only(&dir).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
}
