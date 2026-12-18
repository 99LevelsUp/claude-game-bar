//! `claude-game-bar retire-3x`: removes the status line and hooks that claude-game-bar 3 wrote
//! into Claude Code's settings, once the bar can run as the game-bar plugin.
//!
//! It is meant for 3.x's status line scripts to run in their place: Claude Code hands it the
//! status line's payload on stdin, and whatever it prints is the status line. It removes the 3.x
//! wiring only when both hold:
//!
//! - the payload's `version` meets the lowest Claude Code version the game-bar mod declares, and
//! - the settings enable the game-bar plugin (`enabledPlugins`, the local file over the project's
//!   over the user's, as Claude Code reads them).
//!
//! Otherwise it changes nothing and prints one line naming the remedy. The files it looks at are
//! the user's settings in Claude Code's config home and the project's two files under the
//! payload's `workspace.project_dir`, never a path taken from anywhere else. A file or folder that
//! is a link is left alone, and so is a file that does not parse. An entry goes only when the
//! script path it runs leads into a claude-game-bar package (a folder whose `package.json` names
//! the package); an entry that only looks like one is kept and counted in the line. Before a file
//! is replaced, its content as it was goes to `<file>.bak`; both are written whole, through a
//! temporary file renamed into place. The rewrite holds a lock in the user directory, so two
//! sessions running it at once rewrite each file once. With `GAMEBAR_INERT=1` nothing is written.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use serde_json::Value;

use crate::lock::FileLock;

/// The game-bar mod's manifest, which names the plugin and the lowest Claude Code it runs on.
const MANIFEST: &str = include_str!("../../../mod/.claude-plugin/plugin.json");

/// The lock file in the user directory that one rewrite holds.
pub const LOCK_FILE: &str = "retire-3x.lock";

/// How long a run waits for another run's rewrite before it leaves the work to that one.
const LOCK_WAIT: Duration = Duration::from_secs(2);

/// The most of the payload read; Claude Code's payload is a few kilobytes.
const MAX_PAYLOAD: u64 = 1 << 20;

/// The status line scripts of 3.x, as the tail of the path a command runs.
const STATUSLINE_MARKS: &[&str] = &[
    "src/gamebar-client.sh",
    "src/doombar-client.sh",
    "src/statusline.js",
];

/// The hook script of 3.x, as the tail of the path a hook runs.
const HOOK_MARKS: &[&str] = &["src/hook.js"];

/// The npm package a 3.x script must lie in.
const PACKAGE_NAME: &str = "claude-game-bar";

/// The version line of the advice to stay on 3.x.
const STAY: &str = "or stay on claude-game-bar 3 (npm i -g claude-game-bar@3)";

/// Where a run reads and writes, from the process's environment.
#[derive(Clone, Debug)]
pub struct Places {
    /// Claude Code's config home: `CLAUDE_CONFIG_DIR`, else `~/.claude`.
    pub config_home: Option<PathBuf>,
    /// Where the lock file goes.
    pub user_dir: Option<PathBuf>,
    pub inert: bool,
}

impl Places {
    pub fn from_env() -> Places {
        let config_home = match crate::env::env_nonempty("CLAUDE_CONFIG_DIR") {
            Some(dir) => Some(PathBuf::from(dir)).filter(|p| p.is_absolute()),
            None => crate::env::home_dir().map(|home| home.join(".claude")),
        };
        Places {
            config_home,
            user_dir: crate::env::user_dir(),
            inert: crate::env::inert(),
        }
    }
}

/// What a run did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The 3.x wiring is removed; `kept` entries that only look like it stayed.
    Retired { kept: usize },
    /// Nothing of 3.x's is left to remove; `kept` entries that only look like it stayed.
    Nothing { kept: usize },
    /// The payload names a Claude Code older than the mod's lowest version, or none.
    OldClaudeCode { floor: String },
    /// No settings file enables the game-bar plugin.
    NoPlugin,
    /// A settings file does not hold a JSON object.
    Unreadable(PathBuf),
    /// A settings file, its folder or its backup is a link, or not a plain file.
    Refused(PathBuf),
    /// A settings file could not be rewritten.
    Failed(PathBuf),
    /// `GAMEBAR_INERT=1`: there was wiring to remove, and nothing was written.
    Inert,
    /// Another run holds the lock and is removing the wiring.
    Busy,
}

impl Outcome {
    /// The status line's one line.
    pub fn line(&self) -> String {
        let kept_note = |kept: usize| match kept {
            0 => String::new(),
            1 => " (1 entry that only looks like 3.x's was kept)".to_owned(),
            n => format!(" ({n} entries that only look like 3.x's were kept)"),
        };
        match self {
            Outcome::Retired { kept } => format!(
                "claude-game-bar: the 3.x status line and hooks are removed; the bar runs as the game-bar plugin{}",
                kept_note(*kept)
            ),
            Outcome::Nothing { kept: 0 } => {
                "claude-game-bar: the bar runs as the game-bar plugin".to_owned()
            }
            Outcome::Nothing { kept } => format!(
                "claude-game-bar 4: the 3.x wiring left does not lead into a claude-game-bar package{}; run `claude-game-bar install`",
                kept_note(*kept)
            ),
            Outcome::OldClaudeCode { floor } => format!(
                "claude-game-bar 4 needs Claude Code {floor} or later: update Claude Code, then run `claude-game-bar install`; {STAY}"
            ),
            Outcome::NoPlugin => format!(
                "claude-game-bar 4 runs as a Claude Code plugin: run `claude-game-bar install`; {STAY}"
            ),
            Outcome::Unreadable(file) => format!(
                "claude-game-bar 4: {} is not valid JSON, so the 3.x wiring stays; fix it, then run `claude-game-bar install`",
                file.display()
            ),
            Outcome::Refused(file) => format!(
                "claude-game-bar 4: {} is a link or not a plain file, so the 3.x wiring stays; run `claude-game-bar install`",
                file.display()
            ),
            Outcome::Failed(file) => format!(
                "claude-game-bar 4: {} could not be rewritten; run `claude-game-bar install`",
                file.display()
            ),
            Outcome::Inert => "claude-game-bar 4: inert, so the 3.x wiring stays".to_owned(),
            Outcome::Busy => "claude-game-bar: removing the 3.x status line and hooks".to_owned(),
        }
    }
}

/// `claude-game-bar retire-3x`.
pub fn run() -> ExitCode {
    let mut text = String::new();
    let _ = io::stdin().take(MAX_PAYLOAD).read_to_string(&mut text);
    let payload = serde_json::from_str::<Value>(&text).unwrap_or(Value::Null);
    let line = retire(&payload, &Places::from_env()).line();
    let mut out = io::stdout();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
    ExitCode::SUCCESS
}

/// The plugin's name and the lowest Claude Code version it declares (`engines["claude-code"]`,
/// written `>=X.Y.Z`).
fn manifest() -> (String, String) {
    let v: Value = serde_json::from_str(MANIFEST).unwrap_or(Value::Null);
    let name = v["name"].as_str().unwrap_or("game-bar").to_owned();
    let floor = v["engines"]["claude-code"]
        .as_str()
        .unwrap_or("")
        .trim_start_matches(">=")
        .trim()
        .to_owned();
    (name, floor)
}

/// The numbers of a version such as `2.1.348` or `2.1.348-beta.1` (its release part only).
fn numbers(version: &str) -> Option<Vec<u64>> {
    let release = version.trim().split(['-', '+']).next()?;
    release.split('.').map(|n| n.parse().ok()).collect()
}

/// Whether `version` is at least `floor`; false when either does not read as a version.
fn meets(version: &str, floor: &str) -> bool {
    let (Some(mut v), Some(mut f)) = (numbers(version), numbers(floor)) else {
        return false;
    };
    let len = v.len().max(f.len());
    v.resize(len, 0);
    f.resize(len, 0);
    v >= f
}

/// Which file a setting comes from, lowest precedence first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Scope {
    User,
    Project,
    Local,
}

/// The settings files a run may change: the user's, then the project's two, each once.
fn settings_files(payload: &Value, places: &Places) -> Vec<(Scope, PathBuf)> {
    let mut files = Vec::new();
    if let Some(home) = &places.config_home {
        files.push((Scope::User, home.join("settings.json")));
    }
    if let Some(root) = payload["workspace"]["project_dir"].as_str().map(Path::new)
        && is_plain_absolute(root)
    {
        let dir = root.join(".claude");
        files.push((Scope::Project, dir.join("settings.json")));
        files.push((Scope::Local, dir.join("settings.local.json")));
    }
    let mut seen: Vec<PathBuf> = Vec::new();
    files.retain(|(_, f)| {
        let key = fs::canonicalize(f).unwrap_or_else(|_| f.clone());
        let new = !seen.contains(&key);
        seen.push(key);
        new
    });
    files
}

/// An absolute path with no `.` or `..` in it.
fn is_plain_absolute(path: &Path) -> bool {
    path.is_absolute()
        && path
            .components()
            .all(|c| !matches!(c, Component::CurDir | Component::ParentDir))
}

/// Whether `meta` is a link: a symbolic link, or on Windows any reparse point (a junction too).
fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        meta.file_type().is_symlink() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

/// A settings file as read.
struct Settings {
    text: String,
    value: Value,
}

/// Why a settings file is not used.
enum Skip {
    Unreadable,
    Refused,
}

/// The settings file at `file`: None when it is missing.
fn load(file: &Path) -> Result<Option<Settings>, Skip> {
    if let Some(dir) = file.parent()
        && let Ok(meta) = fs::symlink_metadata(dir)
        && is_link(&meta)
    {
        return Err(Skip::Refused);
    }
    let meta = match fs::symlink_metadata(file) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(Skip::Unreadable),
    };
    if is_link(&meta) || !meta.is_file() {
        return Err(Skip::Refused);
    }
    let text = fs::read_to_string(file).map_err(|_| Skip::Unreadable)?;
    match serde_json::from_str::<Value>(&text) {
        Ok(value @ Value::Object(_)) => Ok(Some(Settings { text, value })),
        _ => Err(Skip::Unreadable),
    }
}

/// Whether the plugin `name` is enabled: the file of highest precedence that names it decides.
fn plugin_enabled(read: &[(Scope, PathBuf, Settings)], name: &str) -> bool {
    let mut decided: Option<(Scope, bool)> = None;
    for (scope, _, s) in read {
        let Some(plugins) = s.value.get("enabledPlugins").and_then(Value::as_object) else {
            continue;
        };
        let entries: Vec<bool> = plugins
            .iter()
            .filter(|(key, _)| key.split('@').next() == Some(name))
            .map(|(_, on)| on.as_bool() == Some(true))
            .collect();
        if entries.is_empty() {
            continue;
        }
        let on = entries.contains(&true);
        if decided.is_none_or(|(at, _)| *scope >= at) {
            decided = Some((*scope, on));
        }
    }
    decided.is_some_and(|(_, on)| on)
}

/// One file's settings with the 3.x wiring removed.
struct Plan {
    value: Value,
    removed: usize,
    kept: usize,
}

/// `settings` without the 3.x status line and hooks that lead into a claude-game-bar package.
fn plan(settings: &Value) -> Plan {
    let mut value = settings.clone();
    let (mut removed, mut kept) = (0, 0);
    let Some(map) = value.as_object_mut() else {
        return Plan {
            value,
            removed,
            kept,
        };
    };
    let statusline = map
        .get("statusLine")
        .and_then(|sl| sl.get("command"))
        .and_then(Value::as_str)
        .map(|c| ownership(c, STATUSLINE_MARKS));
    match statusline {
        Some(Owner::Ours) => {
            map.remove("statusLine");
            removed += 1;
        }
        Some(Owner::LooksLike) => kept += 1,
        _ => {}
    }
    if let Some(Value::Object(events)) = map.get_mut("hooks") {
        let mut changed = false;
        for list in events.values_mut() {
            let Value::Array(groups) = list else {
                continue;
            };
            groups.retain_mut(|group| {
                let Some(Value::Array(hooks)) = group.get_mut("hooks") else {
                    return true;
                };
                let before = hooks.len();
                hooks.retain(|h| match hook_owner(h) {
                    Owner::Ours => false,
                    Owner::LooksLike => {
                        kept += 1;
                        true
                    }
                    Owner::Other => true,
                });
                let gone = before - hooks.len();
                removed += gone;
                changed |= gone > 0;
                !(gone > 0 && hooks.is_empty())
            });
        }
        if changed {
            events.retain(|_, list| !matches!(list, Value::Array(groups) if groups.is_empty()));
            if events.is_empty() {
                map.remove("hooks");
            }
        }
    }
    Plan {
        value,
        removed,
        kept,
    }
}

/// Whose an entry is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Owner {
    /// It runs a 3.x script inside a claude-game-bar package.
    Ours,
    /// It names a 3.x script's path tail, but no package can be told for it.
    LooksLike,
    /// It names no 3.x script, or one inside another package.
    Other,
}

/// Whose a hook is: its command and, in exec form, its arguments.
fn hook_owner(hook: &Value) -> Owner {
    let mut parts: Vec<&str> = Vec::new();
    if let Some(c) = hook.get("command").and_then(Value::as_str) {
        parts.push(c);
    }
    if let Some(Value::Array(args)) = hook.get("args") {
        parts.extend(args.iter().filter_map(Value::as_str));
    }
    let mut owner = Owner::Other;
    for part in parts {
        match ownership(part, HOOK_MARKS) {
            Owner::Ours => owner = Owner::Ours,
            Owner::LooksLike if owner == Owner::Other => owner = Owner::LooksLike,
            _ => {}
        }
    }
    owner
}

/// Whose a command is, by the script paths in it that end in one of `marks`: [`Owner::Ours`] when
/// every one lies in a claude-game-bar package, [`Owner::Other`] when there is none or one lies
/// in another package, [`Owner::LooksLike`] otherwise.
fn ownership(command: &str, marks: &[&str]) -> Owner {
    let owners: Vec<Owner> = script_paths(&command.replace('\\', "/"), marks)
        .iter()
        .map(|(path, mark)| package_of(path, mark))
        .collect();
    if owners.is_empty() || owners.contains(&Owner::Other) {
        Owner::Other
    } else if owners.iter().all(|o| *o == Owner::Ours) {
        Owner::Ours
    } else {
        Owner::LooksLike
    }
}

/// The paths in `text` that end in one of `marks` as a whole path tail: after the start, a slash,
/// a quote or a space, and before the end, a quote, a space or a `;`. A path in quotes runs back
/// to its opening quote; one without runs back to the space, quote or `=` before it.
fn script_paths<'a>(text: &str, marks: &[&'a str]) -> Vec<(String, &'a str)> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    for mark in marks {
        let mut from = 0;
        while let Some(off) = text[from..].find(mark) {
            let at = from + off;
            let end = at + mark.len();
            from = end;
            let before_ok = at == 0 || matches!(bytes[at - 1], b'/' | b'"' | b'\'' | b' ' | b'\t');
            let after = bytes.get(end).copied();
            let after_ok = matches!(after, None | Some(b'"' | b'\'' | b' ' | b'\t' | b';'));
            if !before_ok || !after_ok {
                continue;
            }
            let start = match after {
                Some(q @ (b'"' | b'\'')) => text[..at].rfind(q as char).map_or(0, |i| i + 1),
                _ => text[..at]
                    .rfind([' ', '\t', '"', '\'', '='])
                    .map_or(0, |i| i + 1),
            };
            found.push((text[start..end].to_owned(), *mark));
        }
    }
    found
}

/// The package the script `path` (ending in `mark`) lies in, by the `package.json` in the folder
/// above its `src/`: [`Owner::Ours`] when it names claude-game-bar, [`Owner::Other`] when it
/// names another package, [`Owner::LooksLike`] when the folder is not an absolute plain path or
/// holds no readable `package.json` with a name.
fn package_of(path: &str, mark: &str) -> Owner {
    let root = path[..path.len() - mark.len()].trim_end_matches('/');
    let root = Path::new(root);
    if root.as_os_str().is_empty() || !is_plain_absolute(root) {
        return Owner::LooksLike;
    }
    let name = fs::read_to_string(root.join("package.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v["name"].as_str().map(str::to_owned));
    match name.as_deref() {
        Some(PACKAGE_NAME) => Owner::Ours,
        Some(_) => Owner::Other,
        None => Owner::LooksLike,
    }
}

/// Writes `bytes` to `file` whole: into a temporary file next to it, renamed into place. A file
/// that exists keeps its permissions.
fn write_whole(file: &Path, bytes: &[u8]) -> io::Result<()> {
    let name = file
        .file_name()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?
        .to_string_lossy();
    let tmp = file.with_file_name(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        crate::assets::now_ms()
    ));
    let result = (|| {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        if let Ok(meta) = fs::metadata(file) {
            fs::set_permissions(&tmp, meta.permissions())?;
        }
        fs::rename(&tmp, file)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Replaces `file` with `value`, after keeping `before` in `<file>.bak`.
fn rewrite(file: &Path, before: &str, value: &Value) -> Result<(), Outcome> {
    let mut bak = file.as_os_str().to_owned();
    bak.push(".bak");
    let bak = PathBuf::from(bak);
    match fs::symlink_metadata(&bak) {
        Ok(meta) if is_link(&meta) || !meta.is_file() => return Err(Outcome::Refused(bak)),
        _ => {}
    }
    let failed = |_| Outcome::Failed(file.to_path_buf());
    if fs::read_to_string(&bak).ok().as_deref() != Some(before) {
        write_whole(&bak, before.as_bytes()).map_err(failed)?;
    }
    let mut text = serde_json::to_string_pretty(value).map_err(|_| Outcome::Failed(file.into()))?;
    text.push('\n');
    write_whole(file, text.as_bytes()).map_err(failed)
}

/// Reads the settings files of `payload`; the first that cannot be used ends the run.
fn read_all(files: &[(Scope, PathBuf)]) -> Result<Vec<(Scope, PathBuf, Settings)>, Outcome> {
    let mut read = Vec::new();
    for (scope, file) in files {
        match load(file) {
            Ok(Some(s)) => read.push((*scope, file.clone(), s)),
            Ok(None) => {}
            Err(Skip::Unreadable) => return Err(Outcome::Unreadable(file.clone())),
            Err(Skip::Refused) => return Err(Outcome::Refused(file.clone())),
        }
    }
    Ok(read)
}

/// Removes the 3.x wiring from the settings files of `payload` when Claude Code and the settings
/// are ready for the plugin; says what it did.
pub fn retire(payload: &Value, places: &Places) -> Outcome {
    let (plugin, floor) = manifest();
    let version = payload["version"].as_str().unwrap_or("");
    if !meets(version, &floor) {
        return Outcome::OldClaudeCode { floor };
    }
    let files = settings_files(payload, places);
    let read = match read_all(&files) {
        Ok(r) => r,
        Err(why) => return why,
    };
    if !plugin_enabled(&read, &plugin) {
        return Outcome::NoPlugin;
    }
    let plans: Vec<Plan> = read.iter().map(|(_, _, s)| plan(&s.value)).collect();
    let kept = plans.iter().map(|p| p.kept).sum();
    if plans.iter().all(|p| p.removed == 0) {
        return Outcome::Nothing { kept };
    }
    if places.inert {
        return Outcome::Inert;
    }

    let Some(lock_dir) = &places.user_dir else {
        return Outcome::Failed(PathBuf::from(LOCK_FILE));
    };
    if fs::create_dir_all(lock_dir).is_err() {
        return Outcome::Failed(lock_dir.join(LOCK_FILE));
    }
    let _lock = match FileLock::acquire(&lock_dir.join(LOCK_FILE), LOCK_WAIT) {
        Ok(l) => l,
        Err(_) => return Outcome::Busy,
    };
    // Read again under the lock: another run may have finished the work meanwhile.
    let read = match read_all(&files) {
        Ok(r) => r,
        Err(why) => return why,
    };
    let mut removed = 0;
    let mut kept = 0;
    for (_, file, settings) in &read {
        let p = plan(&settings.value);
        kept += p.kept;
        if p.removed == 0 {
            continue;
        }
        if let Err(why) = rewrite(file, &settings.text, &p.value) {
            return why;
        }
        removed += p.removed;
    }
    if removed == 0 {
        Outcome::Nothing { kept }
    } else {
        Outcome::Retired { kept }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_manifest_names_the_plugin_and_its_floor() {
        let (name, floor) = manifest();
        assert_eq!(name, "game-bar");
        assert!(numbers(&floor).is_some(), "{floor}");
    }

    #[test]
    fn versions_compare_by_their_numbers() {
        assert!(meets("2.1.348", "2.1.348"));
        assert!(meets("2.1.400", "2.1.348"));
        assert!(meets("2.2", "2.1.348"));
        assert!(meets("2.1.348-beta.1", "2.1.348"));
        assert!(!meets("2.1.347", "2.1.348"));
        assert!(!meets("2.1.90", "2.1.348"));
        assert!(!meets("", "2.1.348"));
        assert!(!meets("new", "2.1.348"));
    }

    #[test]
    fn script_paths_are_whole_tails_and_run_back_to_their_quote() {
        let marks = STATUSLINE_MARKS;
        let cases = [
            (
                r#"GAMEBAR_ROOT_HASH=0123456789 . "C:/Program Files/x/src/gamebar-client.sh""#,
                vec!["C:/Program Files/x/src/gamebar-client.sh"],
            ),
            (
                r#"exec "/usr/bin/bash" --norc --noprofile "/opt/x/src/gamebar-client.sh" 0123456789"#,
                vec!["/opt/x/src/gamebar-client.sh"],
            ),
            (
                r#"node /opt/x/src/statusline.js"#,
                vec!["/opt/x/src/statusline.js"],
            ),
            (
                r#"f="/x/src/doombar-client.sh"; . "$f""#,
                vec!["/x/src/doombar-client.sh"],
            ),
            (r#"node /opt/x/mysrc/statusline.js"#, vec![]),
            (r#"node /opt/x/src/statusline.jsx"#, vec![]),
        ];
        for (command, want) in cases {
            let got: Vec<String> = script_paths(command, marks)
                .into_iter()
                .map(|(p, _)| p)
                .collect();
            assert_eq!(got, want, "{command}");
        }
    }

    #[test]
    fn a_project_root_must_be_absolute_and_plain() {
        assert!(!is_plain_absolute(Path::new("work/project")));
        let up = if cfg!(windows) {
            r"C:\work\..\etc"
        } else {
            "/work/../etc"
        };
        assert!(!is_plain_absolute(Path::new(up)));
        let plain = if cfg!(windows) {
            r"C:\work\project"
        } else {
            "/work/project"
        };
        assert!(is_plain_absolute(Path::new(plain)));
    }
}
