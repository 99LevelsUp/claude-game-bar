//! `skin dev`: a downloaded skin copied to an own one, to go on from there.
//!
//! The copy stands before the download from then on, and its scripts may write in its folder. The
//! bar never takes it away: that is up to its user.

use std::fs;
use std::io;
use std::path::Path;
use std::time::Duration;

use super::folder::{MARKER, Marker, find, skins_dir};
use super::store;
use crate::fsx::{is_link, real_dir};

/// How long it waits for a session that is installing something.
const WAIT: Duration = Duration::from_secs(10);

/// Copies what is in the folder `from` to the new folder `to`.
fn copy(from: &Path, to: &Path) -> io::Result<()> {
    if real_dir(from)?.is_none() {
        return Err(io::Error::other(format!("{} is a link", from.display())));
    }
    fs::create_dir(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let (path, target) = (entry.path(), to.join(entry.file_name()));
        let meta = fs::symlink_metadata(&path)?;
        if is_link(&meta) {
            return Err(io::Error::other(format!("{} is a link", path.display())));
        }
        if meta.is_dir() {
            copy(&path, &target)?;
        } else if !meta.is_file() {
            return Err(io::Error::other(format!("{} is no file", path.display())));
        } else {
            fs::copy(&path, &target)?;
        }
    }
    Ok(())
}

/// Makes the skin `name`, which was downloaded as `asked` says, an own one as well.
pub fn start(user_dir: &Path, name: &str, asked: &Marker) -> Result<(), String> {
    let skins = skins_dir(user_dir);
    let failed = |why: String| format!("{name} is not copied: {why}");
    // While it is held, nobody replaces what is copied.
    let _lock = store::lock(&skins, WAIT).map_err(|e| failed(e.to_string()))?;
    let own = skins.join(name);
    if fs::symlink_metadata(&own).is_ok() {
        return Err(failed(format!("{} is there already", own.display())));
    }
    let skin = find(user_dir, name)?;
    if skin.marker.as_ref() != Some(asked) {
        return Err(failed("another version took its place meanwhile".into()));
    }
    let tmp = store::tmp(&skins);
    let copied = copy(&skin.path, &tmp)
        .and_then(|()| fs::remove_file(tmp.join(MARKER)))
        .and_then(|()| fs::rename(&tmp, &own));
    copied.map_err(|e| {
        let _ = fs::remove_dir_all(&tmp);
        failed(e.to_string())
    })
}
