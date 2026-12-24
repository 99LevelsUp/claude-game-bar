//! `claude-game-bar uninstall`: takes the plugin out of Claude Code, has every bar end and removes
//! what the bar made for itself. What the user made stays: own skins, what skins keep, the settings.
//!
//! Sessions that run now may keep their mod, which would start its bar again. So the manifests of the
//! versions go first. Without one a bar that runs ends by itself, and neither the mod nor the binary
//! starts.
//!
//! Beside the install directory and the skins that are marked as downloaded, only files that are the
//! bar's by their names are removed: on Windows the runtime directory is the user's temporary one.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use gamebar_core::dirs::FILE_PREFIX;
use gamebar_core::metrics::models::FAMILY_FILE;
use gamebar_core::metrics::ratelimits::SHARED_RATES_PREFIX;

use super::{LOCKED, Setup, claude, say};
use crate::fsx::real_dir;
use crate::identity::{self, BIN_DIR};
use crate::install::pins::last_use;
use crate::install::verify::MANIFEST;
use crate::install::{InstallLock, check_owner_only};
use crate::settings;
use crate::skins::folder::{downloaded, skins_dir};
use crate::skins::store;

/// How long the bars that run may take to end.
const ENDING: Duration = Duration::from_secs(10);

/// Answers whether all of it was done.
pub fn uninstall(setup: &Setup, out: &mut dyn Write) -> Result<bool, String> {
    let is_out = claude::run(&setup.path, claude::to_uninstall(), out);
    let mut left = Vec::new();
    if fs::symlink_metadata(&setup.install_dir).is_ok() {
        remove_versions(setup, out, &mut left)?;
    }

    let user_dir = setup.user_dir.as_path();
    let skins = skins_dir(user_dir);
    let mut gone: Vec<PathBuf> = downloaded(user_dir).into_iter().map(|d| d.path).collect();
    gone.extend(named(&skins, store::is_its_own));
    let mut files = named(user_dir, |name| {
        [FAMILY_FILE, settings::LOCK].contains(&name)
    });
    files.extend(named(&setup.runtime_dir, |name| {
        name.starts_with(FILE_PREFIX) || name.starts_with(SHARED_RATES_PREFIX)
    }));
    // The bar makes no folder of such a name, so one is somebody else's.
    let is_file = |path: &PathBuf| fs::symlink_metadata(path).is_ok_and(|m| !m.is_dir());
    gone.extend(files.into_iter().filter(is_file));
    for path in gone {
        if let Err(e) = remove(&path) {
            left.push(format!("{}: {e}", path.display()));
        }
    }
    // Only those that are empty now.
    let installs = setup.install_dir.parent();
    for dir in installs
        .into_iter()
        .chain([&*skins, user_dir, &setup.runtime_dir])
    {
        let _ = fs::remove_dir(dir);
    }

    for one in &left {
        say(out, &format!("Not removed: {one}"));
    }
    let kept: Vec<String> = named(user_dir, |_| true)
        .into_iter()
        .flat_map(|path| {
            if path == skins {
                named(&path, |_| true)
            } else {
                vec![path]
            }
        })
        .map(|path| format!("  {}", path.display()))
        .collect();
    let is_done = is_out && left.is_empty();
    let what = if is_done {
        "claude-game-bar is removed."
    } else {
        "claude-game-bar is removed but for what is named above."
    };
    if kept.is_empty() {
        say(out, what);
    } else {
        say(out, &format!("{what} This stays, for it is yours:"));
        say(out, &kept.join("\n"));
    }
    Ok(is_done)
}

/// Has every bar end and removes the install.
fn remove_versions(
    setup: &Setup,
    out: &mut dyn Write,
    left: &mut Vec<String>,
) -> Result<(), String> {
    let dir = &setup.install_dir;
    let failed = |e: io::Error| format!("{}: {e}", dir.display());
    check_owner_only(dir).map_err(failed)?;
    // Nobody places a version meanwhile.
    let lock = InstallLock::acquire(dir, LOCKED).map_err(failed)?;
    let is_real = |path: &Path| real_dir(path).is_ok_and(|m| m.is_some());
    let bin = dir.join(BIN_DIR);
    let mut versions = Vec::new();
    if is_real(&bin) {
        versions = named(&bin, |_| true);
        // What a link leads to is not the bar's.
        versions.retain(|version| is_real(version));
    }
    for version in &versions {
        let manifest = version.join(MANIFEST);
        match fs::remove_file(&manifest) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                return Err(format!("{}: {e}", manifest.display()));
            }
            _ => {}
        }
    }
    let end = Instant::now() + ENDING;
    let runs = |version: &PathBuf| last_use(version, SystemTime::UNIX_EPOCH).is_none();
    while versions.iter().any(runs) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(100));
    }
    if versions.iter().any(runs) {
        left.push("a bar that still runs; it ends with its session".into());
    }
    // Windows deletes no program that runs, but lets it move.
    let placed = identity::of_exe(&setup.exe).placed;
    if cfg!(windows) && placed.is_some_and(|p| p.install_dir == *dir) {
        let name = format!("claude-game-bar-removed-{}.exe", std::process::id());
        let to = std::env::temp_dir().join(name);
        if fs::rename(&setup.exe, &to).is_ok() {
            say(
                out,
                &format!("The program that does this is now {}", to.display()),
            );
        }
    }
    drop(lock);
    if let Err(e) = remove(dir) {
        left.push(format!("{}: {e}", dir.display()));
    }
    Ok(())
}

/// What is in `dir` under a name that `is_wanted`, in the order of the names.
fn named(dir: &Path, is_wanted: impl Fn(&str) -> bool) -> Vec<PathBuf> {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    let wanted = entries.filter(|e| is_wanted(&e.file_name().to_string_lossy()));
    let mut paths: Vec<PathBuf> = wanted.map(|e| e.path()).collect();
    paths.sort();
    paths
}

/// Removes a file, a folder with all that is in it, or a link itself.
fn remove(path: &Path) -> io::Result<()> {
    match real_dir(path)? {
        Some(_) => fs::remove_dir_all(path),
        None => fs::remove_file(path).or_else(|_| fs::remove_dir(path)),
    }
}
