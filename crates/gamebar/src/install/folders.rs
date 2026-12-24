//! Version folders: named for the binary they hold, created owner-only, never overwritten.
//!
//! A folder is named `<version>-<10 hex digits of SHA-256 over the binary>`, so a rebuilt binary
//! of the same version gets a folder of its own. It appears whole or not at all: a version is put
//! together in a folder beside it, checked there and renamed.

use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::time::{Duration, SystemTime};

use semver::Version;

use super::lock::InstallLock;
use super::pins::last_use;
use super::private_dir::{check_owner_only, ensure_owner_only};
use super::record::Record;
use super::verify::{Key, MANIFEST, Release, verified};
use crate::bar::version::binary_name;
use crate::files::{rename, unguessable};
use crate::identity::BIN_DIR;

/// What a folder that is no version, or none any more, begins with.
const ASIDE: &str = ".aside-";

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// A version that no bar runs from, and none started from for this long, is removed.
const UNUSED: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// The version of a folder named as [`Release::folder`] says; None for any other name.
pub fn version_of(folder: &str) -> Option<&str> {
    let (version, hash) = folder.rsplit_once('-')?;
    let hex = hash.len() == 10
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b.to_ascii_lowercase()));
    (hex && !version.is_empty()).then_some(version)
}

/// One spelling of a folder name for comparing: Windows file names ignore case.
pub fn fold(name: &str) -> String {
    if cfg!(windows) {
        name.to_lowercase()
    } else {
        name.to_string()
    }
}

/// Places `binary` as the version that `release` names and returns its folder's name. It becomes the
/// current version, unless there was a higher one: such a one is placed only when it is `asked` for,
/// by the version alone, and changes nothing else.
pub fn place(
    lock: &InstallLock,
    binary: &[u8],
    release: &Release,
    asked: Option<&str>,
    key: Option<&Key>,
) -> Result<String, String> {
    release.check(binary)?;
    release.check_signature(key)?;
    let version = Version::parse(&release.version)
        .map_err(|_| format!("{} is no version", release.version))?;
    let failed = |e: io::Error| format!("the version cannot be placed: {e}");
    let mut record = Record::load(lock.install_dir()).map_err(failed)?;
    let highest = record.highest.as_deref();
    let highest = highest.and_then(|v| Version::parse(v).ok());
    let is_lower = highest.as_ref().is_some_and(|h| version < *h);
    if is_lower && asked != Some(&release.version) {
        let highest = highest.map_or_else(String::new, |h| h.to_string());
        return Err(format!("{version} is older than {highest}, which was here"));
    }
    let bin = lock.install_dir().join(BIN_DIR);
    ensure_owner_only(&bin).map_err(failed)?;
    let name = release.folder();
    let target = bin.join(&name);
    let exe = target.join(binary_name());
    let is_there = check_owner_only(&target).is_ok()
        && verified(&exe, key).is_ok_and(|there| there == *release)
        && may_start(&exe);
    if !is_there {
        let staging = aside(&bin);
        let placed = stage(&staging, binary, release).and_then(|()| {
            // What is there and is not this version is damaged: nothing may start it.
            if target.symlink_metadata().is_ok() {
                rename(&target, &aside(&bin))?;
            }
            rename(&staging, &target)
        });
        if let Err(e) = placed {
            let _ = fs::remove_dir_all(&staging);
            return Err(failed(e));
        }
    }
    if !is_lower {
        record.highest = Some(release.version.clone());
        if record.current.as_ref() != Some(&name) {
            record.previous = record.current.replace(name.clone());
        }
        record.write(lock.install_dir()).map_err(failed)?;
    }
    Ok(name)
}

/// Whether the user may start `exe`; a copy of a backup may have lost that.
#[cfg(unix)]
fn may_start(exe: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(exe).is_ok_and(|m| m.permissions().mode() & 0o100 != 0)
}

#[cfg(windows)]
fn may_start(_: &Path) -> bool {
    true
}

/// A path in `bin` that nobody can know before.
fn aside(bin: &Path) -> std::path::PathBuf {
    bin.join(format!("{ASIDE}{}", unguessable()))
}

/// Puts a version together in the new folder `dir`.
fn stage(dir: &Path, binary: &[u8], release: &Release) -> io::Result<()> {
    ensure_owner_only(dir)?;
    let manifest = release.to_json();
    for (name, bytes, _mode) in [
        (binary_name(), binary, 0o500),
        (MANIFEST.to_owned(), manifest.as_bytes(), 0o400),
    ] {
        let path = dir.join(name);
        let mut file = fs::File::create_new(&path)?;
        file.write_all(bytes)?;
        // The rename must not be there before the bytes are.
        file.sync_all()?;
        let mut permissions = file.metadata()?.permissions();
        #[cfg(unix)]
        std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, _mode);
        #[cfg(windows)]
        permissions.set_readonly(true);
        file.set_permissions(permissions)?;
        drop(file);
        if fs::read(&path)? != bytes {
            return Err(io::Error::other("it was not written as it is"));
        }
    }
    Ok(())
}

/// Removes the versions that no bar runs from and none started from for a month, and what an ended
/// placement left. Does nothing within a day of the last time, or while anybody else holds the
/// install's lock. The current version stays: it is what a mod starts whose own version is not there.
pub fn collect(install_dir: &Path, now_ms: i64) -> io::Result<Vec<String>> {
    let bin = install_dir.join(BIN_DIR);
    let is_recent = |record: &Record| {
        let since = record.collected.map(|at| now_ms.saturating_sub(at));
        since.is_some_and(|since| (0..DAY_MS).contains(&since))
    };
    if is_recent(&Record::read(install_dir)) {
        return Ok(Vec::new());
    }
    check_owner_only(install_dir)?;
    check_owner_only(&bin)?;
    let _lock = InstallLock::acquire(install_dir, Duration::ZERO)?;
    let mut record = Record::load(install_dir)?;
    if is_recent(&record) {
        return Ok(Vec::new());
    }
    // Written first: when a folder cannot be removed, that is tried again tomorrow and not at once.
    record.collected = Some(now_ms);
    record.write(install_dir)?;
    let now = SystemTime::UNIX_EPOCH + Duration::from_millis(u64::try_from(now_ms).unwrap_or(0));
    let mut removed = Vec::new();
    for entry in fs::read_dir(&bin)? {
        let Ok(name) = entry?.file_name().into_string() else {
            continue;
        };
        let folder = bin.join(&name);
        if check_owner_only(&folder).is_err() {
            continue;
        }
        if name.starts_with(ASIDE) {
            let _ = fs::remove_dir_all(&folder);
            continue;
        }
        let is_current = record
            .current
            .as_deref()
            .is_some_and(|c| fold(c) == fold(&name));
        // Asked of the current one too: it deletes what bars that ended left in the folder.
        let is_old = version_of(&name).is_some() && is_unused(&folder, now);
        if is_current || !is_old {
            continue;
        }
        // Renamed first, so that a version is there whole or not at all.
        let aside = aside(&bin);
        if fs::rename(&folder, &aside).is_ok() {
            let _ = fs::remove_dir_all(&aside);
            removed.push(name);
        }
    }
    Ok(removed)
}

fn is_unused(folder: &Path, now: SystemTime) -> bool {
    let placed = fs::metadata(folder).and_then(|m| m.modified());
    let last = placed.ok().and_then(|placed| last_use(folder, placed));
    // A time to come says nothing, so it counts as used.
    last.is_some_and(|at| now.duration_since(at).is_ok_and(|age| age > UNUSED))
}
