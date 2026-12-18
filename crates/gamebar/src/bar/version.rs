//! Which binary draws a session: the one of the version the mod wants.
//!
//! The mod names its version in `hello`. A process of that version draws. A process of another
//! version looks for the wanted one among its install's version folders: the record's current
//! folder first, then the previous one, then any other of that version. When it is there, the
//! process answers `restart` with that folder's binary and ends, and the mod starts that binary.
//! When it is not, the process draws anyway with a notice that it is behind, and looks again
//! about once a minute until it appears (R32).
//!
//! Only a folder of an owner-only install is trusted, as a version switch trusts it. Promoting a
//! version that is not installed (staging, verifying the signature, renaming into a version
//! folder) needs the signature check of the 4.0 plan, which does not exist yet; until it does, no
//! version is promoted.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::identity::{BIN_DIR, Placed};
use crate::install::check_owner_only;
use crate::install::folders::{fold, version_of};
use crate::install::record::Record;

/// How often a process that is behind looks for the wanted version again.
pub const RECHECK: Duration = Duration::from_secs(60);

/// Where the wanted version stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wanted {
    /// It is this binary's own.
    Own,
    /// It is installed: its binary.
    Installed(PathBuf),
    /// It is not installed.
    Missing,
}

/// Where version `wanted` stands for a binary of version `own` placed at `placed`.
pub fn look_up(wanted: &str, own: &str, placed: Option<&Placed>) -> Wanted {
    if wanted == own {
        return Wanted::Own;
    }
    placed
        .and_then(|p| installed(&p.install_dir, wanted))
        .map_or(Wanted::Missing, Wanted::Installed)
}

/// The binary of version `wanted` in the install at `install_dir`, when an owner-only folder of
/// that version holds one.
fn installed(install_dir: &Path, wanted: &str) -> Option<PathBuf> {
    let bin = install_dir.join(BIN_DIR);
    if check_owner_only(install_dir).is_err() || check_owner_only(&bin).is_err() {
        return None;
    }
    let record = Record::read(install_dir);
    let mut folders: Vec<String> = std::fs::read_dir(&bin)
        .ok()?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|name| version_of(name) == Some(wanted))
        .collect();
    folders.sort();
    let rank = |name: &String| {
        let named = |f: &Option<String>| f.as_deref().is_some_and(|f| fold(f) == fold(name));
        if named(&record.current) {
            0
        } else if named(&record.previous) {
            1
        } else {
            2
        }
    };
    folders.sort_by_key(rank);
    folders.into_iter().find_map(|name| {
        let folder = bin.join(&name);
        let exe = folder.join(binary_name());
        (check_owner_only(&folder).is_ok() && exe.is_file()).then_some(exe)
    })
}

/// The binary's file name in a version folder.
pub fn binary_name() -> String {
    format!("claude-game-bar{}", std::env::consts::EXE_SUFFIX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::ensure_owner_only;

    /// An owner-only install with `folders` in its `bin`, each holding a binary.
    fn install(folders: &[&str]) -> (tempfile::TempDir, Placed) {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("install");
        ensure_owner_only(&dir).unwrap();
        ensure_owner_only(&dir.join(BIN_DIR)).unwrap();
        for f in folders {
            let folder = dir.join(BIN_DIR).join(f);
            ensure_owner_only(&folder).unwrap();
            std::fs::write(folder.join(binary_name()), "binary").unwrap();
        }
        let placed = Placed {
            install_dir: dir,
            folder: folders
                .first()
                .map_or("4.0.0-0000000000", |f| f)
                .to_string(),
        };
        (tmp, placed)
    }

    #[test]
    fn an_installed_version_names_its_binary_the_records_folder_first() {
        let (_tmp, placed) = install(&["4.0.0-0123456789", "4.1.0-aaaaaaaaaa", "4.1.0-bbbbbbbbbb"]);
        let bin = placed.install_dir.join(BIN_DIR);
        let exe = |f: &str| bin.join(f).join(binary_name());
        assert_eq!(
            look_up("4.1.0", "4.0.0", Some(&placed)),
            Wanted::Installed(exe("4.1.0-aaaaaaaaaa"))
        );
        Record {
            current: Some("4.1.0-bbbbbbbbbb".into()),
            ..Record::default()
        }
        .write(&placed.install_dir)
        .unwrap();
        assert_eq!(
            look_up("4.1.0", "4.0.0", Some(&placed)),
            Wanted::Installed(exe("4.1.0-bbbbbbbbbb"))
        );
    }

    #[test]
    fn a_folder_without_its_binary_or_of_another_name_is_passed_by() {
        let (_tmp, placed) = install(&["4.0.0-0123456789"]);
        let bin = placed.install_dir.join(BIN_DIR);
        ensure_owner_only(&bin.join("4.1.0-cccccccccc")).unwrap();
        ensure_owner_only(&bin.join("4.1.0")).unwrap();
        std::fs::write(bin.join("4.1.0").join(binary_name()), "x").unwrap();
        assert_eq!(look_up("4.1.0", "4.0.0", Some(&placed)), Wanted::Missing);
        // A binary that runs from no install has no folders to look in.
        assert_eq!(look_up("4.1.0", "4.0.0", None), Wanted::Missing);
    }

    /// The binary a restart hands over to runs as this user: a folder on its way that another user
    /// may write could have planted it, so the version is taken as missing.
    #[cfg(unix)]
    #[test]
    fn a_version_behind_a_folder_others_may_write_is_passed_by() {
        use std::os::unix::fs::PermissionsExt;
        let (_tmp, placed) = install(&["4.0.0-0123456789", "4.1.0-aaaaaaaaaa"]);
        let bin = placed.install_dir.join(BIN_DIR);
        let exe = bin.join("4.1.0-aaaaaaaaaa").join(binary_name());
        for dir in [
            placed.install_dir.clone(),
            bin.clone(),
            bin.join("4.1.0-aaaaaaaaaa"),
        ] {
            let mode = |m| std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(m));
            mode(0o777).unwrap();
            assert_eq!(
                look_up("4.1.0", "4.0.0", Some(&placed)),
                Wanted::Missing,
                "{}",
                dir.display()
            );
            mode(0o700).unwrap();
            assert_eq!(
                look_up("4.1.0", "4.0.0", Some(&placed)),
                Wanted::Installed(exe.clone())
            );
        }
    }

    #[test]
    fn a_folder_name_tells_its_version() {
        assert_eq!(version_of("4.0.0-0123456789"), Some("4.0.0"));
        assert_eq!(version_of("4.0.0-rc.1-abcdefABCD"), Some("4.0.0-rc.1"));
        assert_eq!(version_of("4.0.0-012345678"), None);
        assert_eq!(version_of("4.0.0-xyzxyzxyzx"), None);
        assert_eq!(version_of("-0123456789"), None);
    }
}
