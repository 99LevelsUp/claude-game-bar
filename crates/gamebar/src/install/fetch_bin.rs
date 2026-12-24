//! Downloading the one version that the mod wants.
//!
//! This is no updater: nothing here looks for a newer version. A plugin update brings a mod that
//! names its version, and a bar that is behind fetches exactly that one.

use std::io;
use std::path::Path;
use std::time::Duration;

use semver::Version;

use super::folders::place;
use super::lock::InstallLock;
use super::private_dir::check_owner_only;
use super::verify::{
    Key, MOST_BINARY, MOST_MANIFEST, Release, TARGET, asset, download_path, manifest_asset,
};
use crate::bar::version::installed;
use crate::lock::FileLock;
use crate::skins::download::Server;

/// How long a version is not asked for again after its download failed.
pub const RETRY: Duration = Duration::from_secs(10 * 60);
/// Held by the one process that downloads.
const LOCK: &str = "fetch.lock";
/// How long another process may hold the install while this one places what it has.
const PLACING: Duration = Duration::from_secs(10);

/// Downloads version `wanted` and places it in the install at `install_dir`. Returns whether it is
/// there now; it is not while another process downloads.
pub fn fetch(install_dir: &Path, wanted: &str, server: &Server, key: &Key) -> Result<bool, String> {
    let is_version = Version::parse(wanted).is_ok_and(|v| v.build.is_empty());
    if !is_version {
        return Err("it is no version".into());
    }
    let failed = |e: io::Error| e.to_string();
    check_owner_only(install_dir).map_err(failed)?;
    let _turn = match FileLock::acquire(&install_dir.join(LOCK), Duration::ZERO) {
        Err(e) if e.kind() == io::ErrorKind::TimedOut => return Ok(false),
        turn => turn.map_err(failed)?,
    };
    // Another process may have been faster.
    if installed(install_dir, wanted, Some(key)).is_some() {
        return Ok(true);
    }
    let get = |file: &str, most: usize| {
        let path = format!("{}/{file}", download_path(wanted));
        server.get(&path, most as u64)
    };
    // The small file says first whether the large one is worth it.
    let release = Release::parse(&get(&manifest_asset(TARGET), MOST_MANIFEST)?)?;
    release.check_signature(Some(key))?;
    if release.version != wanted {
        return Err(format!("its manifest is that of {}", release.version));
    }
    let binary = get(&asset(TARGET), MOST_BINARY)?;
    let lock = InstallLock::acquire(install_dir, PLACING).map_err(failed)?;
    place(&lock, &binary, &release, Some(wanted), Some(key))?;
    Ok(true)
}
