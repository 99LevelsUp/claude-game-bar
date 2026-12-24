//! `claude-game-bar install`: places the binary that runs it, has Claude Code install the plugin and
//! adds the bar's own repository as a source of skins.

use std::fs;
use std::io::Write;

use super::{LOCKED, Setup, claude, say};
use crate::bar::version::binary_name;
use crate::identity::BIN_DIR;
use crate::install::folders::place;
use crate::install::verify::{REPOSITORY, released};
use crate::install::{InstallLock, ensure_owner_only};
use crate::settings;
use crate::skins::source::Source;

/// Answers whether all of it was done; an error says why it stopped before a version was placed.
pub fn install(setup: &Setup, out: &mut dyn Write) -> Result<bool, String> {
    let not_released = |why| format!("this binary cannot be installed: {why}");
    let (release, binary) = released(&setup.exe).map_err(not_released)?;
    // Before anything is made for it.
    release.check(&binary).map_err(not_released)?;
    release
        .check_signature(setup.key.as_ref())
        .map_err(not_released)?;

    let dir = &setup.install_dir;
    fs::create_dir_all(&setup.user_dir)
        .map_err(|e| format!("{}: {e}", setup.user_dir.display()))?;
    // Whoever may write to the folder of the installs could put another in the place of this one.
    for dir in dir.parent().into_iter().chain([dir.as_path()]) {
        ensure_owner_only(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let lock = InstallLock::acquire(dir, LOCKED).map_err(|e| e.to_string())?;
    let folder = place(&lock, &binary, &release, None, setup.key.as_ref())?;
    drop(lock);
    let exe = dir.join(BIN_DIR).join(folder).join(binary_name());
    let version = &release.version;
    say(
        out,
        &format!("claude-game-bar {version} is in {}", exe.display()),
    );

    let source = Source::parse(REPOSITORY).ok_or("the bar's repository is no source")?;
    let added = settings::add_source(&setup.user_dir, &source);
    match &added {
        Ok(()) => say(
            out,
            &format!("Its skins come from {source}, a source like any that you add yourself."),
        ),
        Err(why) => say(out, &format!("Its skins have no source: {why}")),
    }
    let is_done = claude::run(&setup.path, claude::to_install(dir), out) && added.is_ok();
    if is_done {
        say(out, "Start a new session of Claude Code to see the bar.");
    }
    // PowerShell, which the installer ran in, takes a quoted path alone for a text.
    let call = if cfg!(windows) { "& " } else { "" };
    say(
        out,
        &format!("To remove it, run: {call}\"{}\" uninstall", exe.display()),
    );
    Ok(is_done)
}
