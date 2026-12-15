//! The install record, `install.json` in the install directory: which version folder is current,
//! which was current before, which a switch is moving to, and which settings files this install
//! wrote with which commands.
//!
//! The record is a cache. The settings files are the ground truth, and the daemon reconciles a
//! record a crashed switch left pending against the commands the settings actually hold. A
//! missing or unreadable record leaves the binary working: it counts as current and owns no
//! settings.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Map, Value, json};

use super::folders::{check_owner_only, fold};
use super::lock::InstallLock;
use crate::identity::BIN_DIR;

/// The record file inside an install directory.
pub const RECORD_FILE: &str = "install.json";

/// How long a switch waits for another writer to finish.
pub const LOCK_WAIT: Duration = Duration::from_secs(10);

/// What the install wrote into one settings file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Wiring {
    pub file: PathBuf,
    /// Every command this install wrote there: the statusLine command and the hook commands.
    pub commands: Vec<String>,
}

/// The install record.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Record {
    /// How the install arrived: `standalone`, `npm` or `checkout`.
    pub channel: Option<String>,
    /// The version folder the settings name.
    pub current: Option<String>,
    /// The folder that was current before it.
    pub previous: Option<String>,
    /// The folder a switch is moving to; set while the settings are being written.
    pub pending: Option<String>,
    pub settings: Vec<Wiring>,
}

impl Record {
    /// Reads the record of `install_dir`. Missing, unreadable or malformed reads as the empty
    /// record: nothing current, no settings owned.
    pub fn read(install_dir: &Path) -> Record {
        std::fs::read(install_dir.join(RECORD_FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .map(|v| Record::from_json(&v))
            .unwrap_or_default()
    }

    fn from_json(v: &Value) -> Record {
        let text = |key: &str| v.get(key).and_then(Value::as_str).map(str::to_string);
        let settings = v
            .get("settings")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(|w| {
                        let file = w.get("file")?.as_str()?;
                        let commands = w
                            .get("commands")?
                            .as_array()?
                            .iter()
                            .filter_map(|c| c.as_str().map(str::to_string))
                            .collect();
                        Some(Wiring {
                            file: PathBuf::from(file),
                            commands,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Record {
            channel: text("channel"),
            current: text("current"),
            previous: text("previous"),
            pending: text("pending"),
            settings,
        }
    }

    fn to_json(&self) -> Value {
        let settings: Vec<Value> = self
            .settings
            .iter()
            .map(|w| json!({ "file": w.file.to_string_lossy(), "commands": w.commands }))
            .collect();
        let mut map = Map::new();
        map.insert("channel".into(), json!(self.channel));
        map.insert("current".into(), json!(self.current));
        map.insert("previous".into(), json!(self.previous));
        map.insert("pending".into(), json!(self.pending));
        map.insert("settings".into(), Value::Array(settings));
        Value::Object(map)
    }

    /// Writes the record into `install_dir`; a reader never sees it half written.
    pub fn write(&self, install_dir: &Path) -> io::Result<()> {
        let mut text = serde_json::to_string_pretty(&self.to_json())
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        text.push('\n');
        crate::assets::write_atomic(&install_dir.join(RECORD_FILE), &text)
    }

    /// Every version folder something in the record may still run: current, previous, pending
    /// and each folder a recorded command names (folded for comparing). Garbage collection keeps
    /// all of them.
    pub fn folders_in_use(&self, install_dir: &Path) -> HashSet<String> {
        let mut keep: HashSet<String> = [&self.current, &self.previous, &self.pending]
            .into_iter()
            .flatten()
            .map(|f| fold(f))
            .collect();
        for wiring in &self.settings {
            for command in &wiring.commands {
                keep.extend(folders_named(command, install_dir));
            }
        }
        keep
    }
}

/// One spelling of a path inside a command: forward slashes, and on Windows lower case.
fn norm(s: &str) -> String {
    let s = s.replace('\\', "/");
    if cfg!(windows) { s.to_lowercase() } else { s }
}

/// The version folders of `install_dir` that `command` names (folded for comparing).
pub fn folders_named(command: &str, install_dir: &Path) -> HashSet<String> {
    let mut prefix = norm(&install_dir.to_string_lossy());
    while prefix.ends_with('/') {
        prefix.pop();
    }
    prefix.push('/');
    prefix.push_str(BIN_DIR);
    prefix.push('/');
    let command = norm(command);
    let mut found = HashSet::new();
    let mut from = 0;
    while let Some(at) = command[from..].find(&prefix) {
        let start = from + at + prefix.len();
        let rest = &command[start..];
        let end = rest.find(['/', '"', '\'', ' ']).unwrap_or(rest.len());
        if end > 0 {
            found.insert(fold(&rest[..end]));
        }
        from = start;
    }
    found
}

/// The version folders of `install_dir` a settings file's statusLine and hook commands name.
pub fn folders_named_in_settings(file: &Path, install_dir: &Path) -> HashSet<String> {
    let Ok(bytes) = std::fs::read(file) else {
        return HashSet::new();
    };
    let Ok(settings) = serde_json::from_slice::<Value>(&bytes) else {
        return HashSet::new();
    };
    let mut commands = Vec::new();
    if let Some(sl) = settings.get("statusLine") {
        collect_commands(sl, &mut commands);
    }
    if let Some(hooks) = settings.get("hooks") {
        collect_commands(hooks, &mut commands);
    }
    commands
        .iter()
        .flat_map(|c| folders_named(c, install_dir))
        .collect()
}

/// Every string value under a key named `command`, at any depth.
fn collect_commands(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(map) => {
            for (key, value) in map {
                match value {
                    Value::String(s) if key == "command" => out.push(s.clone()),
                    _ => collect_commands(value, out),
                }
            }
        }
        Value::Array(list) => list.iter().for_each(|x| collect_commands(x, out)),
        _ => {}
    }
}

/// What [`switch`] did.
#[derive(Debug, PartialEq, Eq)]
pub enum Switched {
    /// The target was already current; nothing was written.
    AlreadyCurrent,
    /// The settings now name the target, and the record says so.
    Done,
}

/// Moves `install_dir` to the version folder `target`, under the install lock: checks that the
/// install directory, its `bin` folder and the target folder are private to this user, marks the
/// record pending together with every settings file in `files` (so a crash after the settings
/// write still finds them), lets `write_settings` write the settings and return what it wrote,
/// then marks the target current and the old current previous. A failed check stops the switch before
/// anything is written. When `write_settings` fails the record stays pending, and the next
/// [`reconcile`] settles it from what the settings hold. `write_settings` writes only settings
/// that still hold the commands the record it is given says this install wrote; otherwise it
/// returns the wiring unchanged and writes nothing, because another install owns them.
pub fn switch(
    install_dir: &Path,
    target: &str,
    files: &[PathBuf],
    write_settings: impl FnOnce(&Record) -> io::Result<Vec<Wiring>>,
) -> io::Result<Switched> {
    let _lock = InstallLock::acquire(install_dir, LOCK_WAIT)?;
    let bin = install_dir.join(BIN_DIR);
    for dir in [install_dir, bin.as_path(), bin.join(target).as_path()] {
        check_owner_only(dir)?;
    }
    let mut record = Record::read(install_dir);
    if record.current.as_deref() == Some(target) && record.pending.is_none() {
        return Ok(Switched::AlreadyCurrent);
    }
    record.pending = Some(target.to_string());
    for file in files {
        if !record.settings.iter().any(|w| &w.file == file) {
            record.settings.push(Wiring {
                file: file.clone(),
                commands: Vec::new(),
            });
        }
    }
    record.write(install_dir)?;
    let wiring = write_settings(&record)?;
    if record.current.as_deref() != Some(target) {
        record.previous = record.current.take();
    }
    record.current = Some(target.to_string());
    record.pending = None;
    record.settings = wiring;
    record.write(install_dir)?;
    Ok(Switched::Done)
}

/// Settles a record a switch left pending, under the install lock: when a recorded settings file
/// names the pending folder, the switch reached the settings and the pending folder becomes
/// current; otherwise the switch never got that far and the pending mark is dropped. Returns the
/// record as it stands afterwards.
pub fn reconcile(install_dir: &Path) -> io::Result<Record> {
    let _lock = InstallLock::acquire(install_dir, LOCK_WAIT)?;
    let mut record = Record::read(install_dir);
    let Some(pending) = record.pending.take() else {
        return Ok(record);
    };
    let reached = record
        .settings
        .iter()
        .any(|w| folders_named_in_settings(&w.file, install_dir).contains(&fold(&pending)));
    if reached {
        if record.current.as_deref() != Some(pending.as_str()) {
            record.previous = record.current.take();
        }
        record.current = Some(pending);
    }
    record.write(install_dir)?;
    Ok(record)
}
