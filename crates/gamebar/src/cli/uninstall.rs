//! `claude-game-bar uninstall`: takes the plugin out of Claude Code, has every bar end and removes
//! what the bar made for itself. What the user made stays: own skins, what skins keep, the settings.
//!
//! Sessions that run now may keep their mod, which would start its bar again. So the manifests of the
//! versions go first. Without one a bar that runs ends by itself, and neither the mod nor the binary
//! starts.
//!
//! Beside the install directory and the skins that are marked as downloaded, only files that are the
//! bar's by their whole names are removed: on Windows the runtime directory is the user's temporary
//! one.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use gamebar_core::metrics::models::FAMILY_FILE;
use gamebar_core::metrics::ratelimits::SHARED_RATES_PREFIX;

use super::{LOCKED, Setup, claude, say};
use crate::fsx::real_dir;
use crate::identity::{self, BIN_DIR};
use crate::install::pins::last_use;
use crate::install::verify::MANIFEST;
use crate::install::{InstallLock, check_owner_only};
use crate::lease;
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
        [FAMILY_FILE, settings::LOCK].contains(&name) || name.starts_with(settings::TOLD)
    });
    files.extend(named(&setup.runtime_dir, is_shared));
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
    for dir in installs.into_iter().chain([&*skins, user_dir]) {
        let _ = fs::remove_dir(dir);
    }
    remove_empty_unless(&setup.runtime_dir, &std::env::temp_dir());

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
        // On its own drive only, and the temporary directory may be on another.
        let to = move_out(&setup.exe, [&std::env::temp_dir(), &setup.user_dir]);
        if let Some(to) = to {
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

/// Whether a bar gives a file in the runtime directory this name: a measurement or the limits that
/// sessions share, with its lock or on its way there. The files of one session stay in memory.
fn is_shared(name: &str) -> bool {
    let is_random = |hex: &str| hex.len() == 16 && hex.bytes().all(|b| b.is_ascii_hexdigit());
    let written = name.strip_suffix(".tmp").and_then(|n| n.rsplit_once('.'));
    let name = match written.filter(|(_, hex)| is_random(hex)) {
        Some((name, _)) => name,
        None => name.strip_suffix(".lock").unwrap_or(name),
    };
    let is_plain = |text: &str| {
        let is_known = |b: u8| b.is_ascii_alphanumeric() || b"-_".contains(&b);
        !text.is_empty() && text.bytes().all(is_known)
    };
    let Some(stem) = name.strip_suffix(".json") else {
        return false;
    };
    if let Some(key) = stem.strip_prefix(SHARED_RATES_PREFIX) {
        return is_plain(key);
    }
    let measured = stem.strip_prefix(lease::PREFIX);
    measured
        .and_then(|rest| rest.rsplit_once(".v"))
        .is_some_and(|(what, version)| is_plain(what) && version.parse::<u32>().is_ok())
}

/// Removes `dir` when it is empty and surely not the temporary directory `temp`, which is not the
/// bar's.
fn remove_empty_unless(dir: &Path, temp: &Path) {
    if let (Ok(real), Ok(temp)) = (dir.canonicalize(), temp.canonicalize())
        && real != temp
    {
        let _ = fs::remove_dir(dir);
    }
}

/// Moves the program `exe` into the first of `folders` that takes it.
fn move_out(exe: &Path, folders: [&PathBuf; 2]) -> Option<PathBuf> {
    let name = format!("claude-game-bar-removed-{}.exe", std::process::id());
    let mut targets = folders.into_iter().map(|folder| folder.join(&name));
    targets.find(|to| fs::rename(exe, to).is_ok())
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

#[cfg(test)]
mod tests {
    use gamebar_core::metrics::ratelimits::shared_rates_file_name;

    use super::*;
    use crate::files::temporary;

    #[test]
    fn only_what_a_bar_writes_is_shared() {
        let dir = Path::new("rt");
        let of = |path: &Path| path.file_name().unwrap().to_string_lossy().into_owned();
        let made = [
            of(&lease::file(dir, "git-0f")),
            shared_rates_file_name(None),
            shared_rates_file_name(Some("0f1e")),
        ];
        for name in &made {
            let file = dir.join(name);
            for made in [lease::lock_of(&file), temporary(&file), file] {
                assert!(is_shared(&of(&made)), "{made:?}");
            }
            for end in [".bak", ".tmp", ".mine.tmp", ".lock.zip"] {
                assert!(!is_shared(&format!("{name}{end}")), "{name}{end}");
            }
        }
        for name in [
            "gamebar_recording.mp4",
            "gamebar_project.json",
            "gamebar_shared_notes.json",
            "gamebar_shared_my notes.v1.json",
            "claude-game-bar-ratelimits-.json",
            "gamebar_shared_",
        ] {
            assert!(!is_shared(name), "{name}");
        }
    }

    #[test]
    fn the_temporary_directory_stays_however_empty() {
        let tmp = tempfile::tempdir().unwrap();
        let (temp, own) = (tmp.path().join("temp"), tmp.path().join("own"));
        fs::create_dir(&temp).unwrap();
        fs::create_dir(&own).unwrap();
        remove_empty_unless(&temp, &own.join("../temp"));
        remove_empty_unless(&own, &tmp.path().join("unknown"));
        assert!(temp.exists() && own.exists());
        remove_empty_unless(&own, &temp);
        assert!(temp.exists() && !own.exists());
    }

    #[test]
    fn a_program_moves_to_the_first_folder_that_takes_it() {
        let tmp = tempfile::tempdir().unwrap();
        let exe = tmp.path().join("exe");
        fs::write(&exe, "x").unwrap();
        let (none, there) = (tmp.path().join("none"), tmp.path().join("there"));
        fs::create_dir(&there).unwrap();
        assert_eq!(move_out(&exe, [&none, &none]), None);
        let to = move_out(&exe, [&none, &there]).unwrap();
        assert!(to.starts_with(&there) && to.exists() && !exe.exists());
    }
}
