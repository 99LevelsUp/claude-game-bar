//! Settings the binary reads from its environment, and the directories they point at.

use std::path::PathBuf;
use std::time::Duration;

/// A variable's value, or None when it is unset or empty.
pub fn env_nonempty(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.is_empty())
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

/// The variable that names the user's home directory.
pub const HOME_KEY: &str = if cfg!(windows) { "USERPROFILE" } else { "HOME" };

/// A setting in milliseconds, read by [`gamebar_core::dirs::env_num`]: unset, empty or not a
/// finite number means `default`; a negative value is none, one too large to hold is the longest
/// there is.
pub fn env_millis(setting: Option<&str>, default: Duration) -> Duration {
    millis(gamebar_core::dirs::env_num(
        setting,
        default.as_secs_f64() * 1000.0,
    ))
}

/// `ms` milliseconds as a duration: a negative count is none, one too large to hold is the
/// longest there is.
pub fn millis(ms: f64) -> Duration {
    Duration::try_from_secs_f64(ms.max(0.0) / 1000.0).unwrap_or(Duration::MAX)
}
