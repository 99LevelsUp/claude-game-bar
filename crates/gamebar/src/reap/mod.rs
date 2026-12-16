//! The Git Bash statusLine wrapper reaper and the MSYS process count.
//!
//! Claude Code runs the statusLine command through Git Bash on Windows, and a wrapper whose MSYS
//! start went wrong hangs for seconds while holding the machine-wide MSYS section; the wrappers
//! pile up and the section never gets a moment without a holder. Killing the stale wrappers heals
//! it. Everything here goes through native process APIs: never `powershell.exe`, `tasklist`,
//! `taskkill`, `wmic` or a shell, any of which would add to the load it measures.
//!
//! What is reaped: a `bash.exe` or `sh.exe` process at least `min_age` old whose command line
//! runs the 4.0 binary in a tick mode, or one of 3.x's statusLine commands (`statusline.js`,
//! `gamebar-client.sh`, `doombar-client.sh`) during the release that still forwards from 3.x.
//! What is never touched: any other process, a wrapper younger than `min_age` (a healthy tick
//! takes well under a second), a process whose command line cannot be read, this process, and a
//! process that is no longer the one that was listed (checked by its creation time, through the
//! same handle that terminates it).

use std::time::Duration;

#[cfg(windows)]
mod windows;

/// One process as the reaper sees it.
#[derive(Clone, Debug)]
pub struct ProcInfo {
    pub pid: u32,
    /// The image name, such as `bash.exe`.
    pub name: String,
    /// The command line; `None` when it could not be read.
    pub cmdline: Option<String>,
    pub age: Duration,
}

/// The age from which a wrapper counts as stale (a healthy tick takes about 0.3 s).
pub const DEFAULT_MIN_AGE: Duration = Duration::from_secs(10);

/// The binary's modes a statusLine wrapper may run.
pub const TICK_MODES: &[&str] = &["tick", "probe-tick"];

/// The binary's name, without `.exe`.
pub const BINARY_NAME: &str = "claude-game-bar";

/// The image name is a Git Bash or MSYS shell.
pub fn is_shell_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("bash.exe") || name.eq_ignore_ascii_case("sh.exe")
}

/// 3.x's statusLine commands, matched case-insensitively anywhere in the command line.
const LEGACY_PATTERNS: &[&str] = &["statusline.js", "gamebar-client.sh", "doombar-client.sh"];

/// Whether a command line runs a statusLine tick: the 4.0 binary (a path ending in
/// `claude-game-bar` or `claude-game-bar.exe`, optionally quoted, the quote possibly escaped with a
/// backslash as Windows quotes a `bash -c` argument) followed by a tick mode as the
/// next word, or one of 3.x's statusLine commands.
pub fn runs_tick(cmdline: &str) -> bool {
    let line = cmdline.to_ascii_lowercase();
    if LEGACY_PATTERNS.iter().any(|p| line.contains(p)) {
        return true;
    }
    let bytes = line.as_bytes();
    let mut from = 0;
    while let Some(off) = line[from..].find(BINARY_NAME) {
        let at = from + off;
        from = at + BINARY_NAME.len();
        if at > 0 && !matches!(bytes[at - 1], b'/' | b'\\' | b'"' | b'\'' | b' ' | b'\t') {
            continue;
        }
        let mut rest = &line[from..];
        rest = rest.strip_prefix(".exe").unwrap_or(rest);
        rest = rest.trim_start_matches(['"', '\'', '\\']);
        let trimmed = rest.trim_start_matches([' ', '\t']);
        if trimmed.len() == rest.len() {
            continue;
        }
        let word_end = trimmed
            .find([' ', '\t', '"', '\'', '\\'])
            .unwrap_or(trimmed.len());
        if TICK_MODES.contains(&&trimmed[..word_end]) {
            return true;
        }
    }
    false
}

/// The pids to terminate: stale Git Bash statusLine wrappers, never `own_pid`.
pub fn select_stale(procs: &[ProcInfo], min_age: Duration, own_pid: u32) -> Vec<u32> {
    procs
        .iter()
        .filter(|p| p.pid > 0 && p.pid != own_pid)
        .filter(|p| is_shell_name(&p.name))
        .filter(|p| p.age >= min_age)
        .filter(|p| p.cmdline.as_deref().is_some_and(runs_tick))
        .map(|p| p.pid)
        .collect()
}

/// 3.x's default for `GAMEBAR_REAP_TICK`: how often the reaper runs.
pub const DEFAULT_REAP_EVERY: Duration = Duration::from_secs(15);

/// The shortest time between two reaper runs, whatever `GAMEBAR_REAP_TICK` says: 3.x took 0 to
/// mean "no throttle", which in a thread of its own would mean a reaper that never rests.
pub const MIN_REAP_EVERY: Duration = Duration::from_secs(1);

/// When to reap: from `GAMEBAR_MSYS_REAP` (0 turns it off), `GAMEBAR_INERT` (1 turns it off),
/// `GAMEBAR_MSYS_REAP_AGE` (milliseconds, the stale age) and `GAMEBAR_REAP_TICK` (milliseconds
/// between two runs, read as 3.x's `envNum` reads it, at least [`MIN_REAP_EVERY`]).
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub enabled: bool,
    pub min_age: Duration,
    pub every: Duration,
}

impl Settings {
    /// The settings from this process's environment.
    pub fn from_env() -> Settings {
        Settings::from_vars(|k| std::env::var(k).ok())
    }

    /// The settings from the variables `var` answers.
    pub fn from_vars(var: impl Fn(&str) -> Option<String>) -> Settings {
        let off = var("GAMEBAR_MSYS_REAP").as_deref() == Some("0")
            || var("GAMEBAR_INERT").as_deref() == Some("1");
        let min_age = var("GAMEBAR_MSYS_REAP_AGE")
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map_or(DEFAULT_MIN_AGE, Duration::from_millis);
        let every = crate::daemon::sessions::env_millis(
            var("GAMEBAR_REAP_TICK").as_deref(),
            DEFAULT_REAP_EVERY,
        );
        Settings {
            enabled: !off,
            min_age,
            every: every.max(MIN_REAP_EVERY),
        }
    }
}

/// Terminates the stale wrappers on this machine; returns how many were terminated. Does nothing
/// when reaping is off or off Windows.
pub fn reap_stale(settings: Settings) -> usize {
    if !settings.enabled {
        return 0;
    }
    #[cfg(windows)]
    {
        windows::reap_stale(settings.min_age)
    }
    #[cfg(not(windows))]
    {
        0
    }
}

/// The Git Bash shells the reaper would consider when it ran as `user`: those it can open whose
/// token runs as `user`. Tests use it to show that another user's shells are never candidates;
/// it terminates nothing. Empty off Windows.
#[doc(hidden)]
pub fn shells_of(user: &crate::ipc::UserId) -> Vec<ProcInfo> {
    #[cfg(windows)]
    {
        windows::shells_of(user)
    }
    #[cfg(not(windows))]
    {
        let _ = user;
        Vec::new()
    }
}

/// The number of live `bash.exe` and `sh.exe` processes; `None` off Windows or when the process
/// list cannot be read.
pub fn msys_count() -> Option<usize> {
    #[cfg(windows)]
    {
        windows::msys_count()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Whether a process with this pid is running.
pub fn is_alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        windows::is_alive(pid)
    }
    #[cfg(unix)]
    {
        let Ok(pid) = libc::pid_t::try_from(pid) else {
            return false;
        };
        // SAFETY: signal 0 only checks that the process exists and may be signalled.
        unsafe { libc::kill(pid, 0) == 0 }
    }
}

/// Terminates the process with this pid (Windows: `TerminateProcess`; Unix: SIGKILL). For
/// processes the caller started itself; the reaper uses its own creation-time-checked path.
pub fn terminate(pid: u32) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        windows::terminate(pid)
    }
    #[cfg(unix)]
    {
        let pid = libc::pid_t::try_from(pid)
            .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
        // SAFETY: plain call.
        if unsafe { libc::kill(pid, libc::SIGKILL) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(vars: &[(&str, &str)]) -> Settings {
        Settings::from_vars(|k| {
            vars.iter()
                .find(|(name, _)| *name == k)
                .map(|(_, v)| v.to_string())
        })
    }

    #[test]
    fn reaping_is_on_unless_turned_off_or_inert() {
        assert!(settings(&[]).enabled);
        assert!(settings(&[("GAMEBAR_MSYS_REAP", "1")]).enabled);
        assert!(!settings(&[("GAMEBAR_MSYS_REAP", "0")]).enabled);
        assert!(!settings(&[("GAMEBAR_INERT", "1")]).enabled);
        assert!(settings(&[("GAMEBAR_INERT", "0")]).enabled);
    }

    #[test]
    fn the_stale_age_comes_from_its_setting() {
        assert_eq!(settings(&[]).min_age, DEFAULT_MIN_AGE);
        let s = settings(&[("GAMEBAR_MSYS_REAP_AGE", "2500")]);
        assert_eq!(s.min_age, Duration::from_millis(2500));
        let s = settings(&[("GAMEBAR_MSYS_REAP_AGE", "soon")]);
        assert_eq!(s.min_age, DEFAULT_MIN_AGE);
    }

    #[test]
    fn the_period_comes_from_its_setting_and_is_at_least_a_second() {
        assert_eq!(settings(&[]).every, DEFAULT_REAP_EVERY);
        assert_eq!(
            settings(&[("GAMEBAR_REAP_TICK", "0")]).every,
            MIN_REAP_EVERY
        );
        let s = settings(&[("GAMEBAR_REAP_TICK", "60000")]);
        assert_eq!(s.every, Duration::from_secs(60));
    }
}
