//! Settings the binary reads from its environment, and the directories they point at.

use std::path::PathBuf;

/// A variable's value, or None when it is unset or empty.
pub fn env_nonempty(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.is_empty())
}

/// `GAMEBAR_INERT=1`: no reaping, no updates, no detached starts, no settings writes and no
/// network access. Tests and replays set it.
pub fn inert() -> bool {
    std::env::var("GAMEBAR_INERT").as_deref() == Ok("1")
}

/// The runtime directory: `GAMEBAR_RUNTIME_DIR` when set; on Windows the temp directory; else
/// `$XDG_RUNTIME_DIR/gamebar` when that is an absolute path that is missing or owned by this
/// user, else `/tmp/gamebar-<euid>` (the rule 3.x uses).
pub fn runtime_dir() -> PathBuf {
    if let Some(dir) = env_nonempty("GAMEBAR_RUNTIME_DIR") {
        return PathBuf::from(dir);
    }
    default_runtime_dir(env_nonempty)
}

/// The runtime directory when `GAMEBAR_RUNTIME_DIR` is not set, with `env` answering the
/// variables the rule reads (a value that is unset or empty is None). On Windows that is the
/// temp directory, which always comes from this process's own environment, as every other mode
/// of the binary finds it there.
pub fn default_runtime_dir(env: impl Fn(&str) -> Option<String>) -> PathBuf {
    #[cfg(windows)]
    {
        let _ = env;
        std::env::temp_dir()
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid cannot fail.
        let euid = unsafe { libc::geteuid() };
        if let Some(xdg) = env("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
            let xdg = PathBuf::from(xdg);
            if xdg.is_absolute() {
                match std::fs::metadata(&xdg) {
                    Ok(m) if m.uid() == euid => return xdg.join("gamebar"),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        return xdg.join("gamebar");
                    }
                    _ => {}
                }
            }
        }
        PathBuf::from(format!("/tmp/gamebar-{euid}"))
    }
}

/// The package root: the folder that holds `src/games/`, which a render reads the games from.
///
/// Looked for in the binary's own folder and in up to three folders above it, which covers a
/// version folder that carries the games next to the binary, a package whose binary sits in a
/// subfolder, and a checkout's `target/<profile>/` and `target/<profile>/deps/`. Failing that, the
/// checkout this binary was built from, when it is still there (a binary copied out of its build
/// folder, as the tests copy one into an install layout). Failing that too, the binary's own
/// folder, where the render then finds no games and says so.
pub fn package_root() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    let exe = exe.to_string_lossy();
    // Node's `path`, which the render's paths follow, does not know Windows' verbatim prefix.
    let exe = PathBuf::from(exe.strip_prefix(r"\\?\").unwrap_or(&exe));
    let exe_dir = exe.parent().map(PathBuf::from).unwrap_or_default();
    let built_from = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .map(PathBuf::from);
    exe_dir
        .ancestors()
        .take(4)
        .map(PathBuf::from)
        .chain(built_from)
        .find(|dir| holds_games(dir))
        .unwrap_or(exe_dir)
}

/// Whether `dir` holds the games, `src/games/`.
fn holds_games(dir: &std::path::Path) -> bool {
    dir.join("src").join("games").is_dir()
}

/// The variable that names the user's home directory.
pub const HOME_KEY: &str = if cfg!(windows) { "USERPROFILE" } else { "HOME" };

/// The user's home directory: `USERPROFILE` on Windows, `HOME` elsewhere.
pub fn home_dir() -> Option<PathBuf> {
    env_nonempty(HOME_KEY).map(PathBuf::from)
}

/// The user directory: `GAMEBAR_USER_DIR`, else `~/.claude/claude-game-bar`. None when neither
/// the variable nor a home directory is known.
pub fn user_dir() -> Option<PathBuf> {
    if let Some(dir) = env_nonempty("GAMEBAR_USER_DIR") {
        return Some(PathBuf::from(dir));
    }
    home_dir().map(|home| home.join(".claude").join("claude-game-bar"))
}
