//! The install record, `install.json` in the install directory: which version folder is current,
//! which was current before, which a switch is moving to, and which settings files this install
//! wrote with which commands.
//!
//! The record is a cache. The settings files are the ground truth, and the first bar process
//! after a crash reconciles a record a crashed switch left pending against the commands the settings actually hold. A
//! missing or unreadable record leaves the binary working: it counts as current and owns no
//! settings.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

use super::folders::fold;
use super::lock::InstallLock;
use super::private_dir::check_owner_only;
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
    /// What the switch in progress is about to write into each settings file; empty when no
    /// switch is pending.
    pub planned: Vec<Wiring>,
}

impl Record {
    /// Reads the record of `install_dir`. Missing, unreadable or malformed reads as the empty
    /// record: nothing current, no settings owned. A writer, or anything that acts on what the
    /// record says, uses [`Record::try_read`] instead.
    pub fn read(install_dir: &Path) -> Record {
        Record::try_read(install_dir).unwrap_or_default()
    }

    /// Reads the record of `install_dir`. A missing or malformed record is the empty record, as
    /// [`Record::read`] gives it; any other failure to read the file (a sharing violation while a
    /// writer replaces it, a permission error) is the error, so it is never taken for "no record".
    pub fn try_read(install_dir: &Path) -> io::Result<Record> {
        let bytes = match std::fs::read(install_dir.join(RECORD_FILE)) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Record::default()),
            Err(e) => return Err(e),
        };
        Ok(serde_json::from_slice::<Value>(&bytes)
            .map(|v| Record::from_json(&v))
            .unwrap_or_default())
    }

    fn from_json(v: &Value) -> Record {
        let text = |key: &str| v.get(key).and_then(Value::as_str).map(str::to_string);
        Record {
            channel: text("channel"),
            current: text("current"),
            previous: text("previous"),
            pending: text("pending"),
            settings: wirings_from_json(v.get("settings")),
            planned: wirings_from_json(v.get("planned")),
        }
    }

    fn to_json(&self) -> Value {
        json!({
            "channel": self.channel,
            "current": self.current,
            "previous": self.previous,
            "pending": self.pending,
            "settings": wirings_to_json(&self.settings),
            "planned": wirings_to_json(&self.planned),
        })
    }

    /// Makes `folder` current, the old current previous, and clears the pending mark and plan.
    fn promote(&mut self, folder: String) {
        if self.current.as_deref() != Some(folder.as_str()) {
            self.previous = self.current.take();
        }
        self.current = Some(folder);
        self.pending = None;
        self.planned.clear();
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
        for wiring in self.settings.iter().chain(&self.planned) {
            for command in &wiring.commands {
                keep.extend(folders_named(command, install_dir));
            }
        }
        keep
    }
}

fn wirings_from_json(list: Option<&Value>) -> Vec<Wiring> {
    let Some(list) = list.and_then(Value::as_array) else {
        return Vec::new();
    };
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
}

fn wirings_to_json(list: &[Wiring]) -> Vec<Value> {
    list.iter()
        .map(|w| json!({ "file": w.file.to_string_lossy(), "commands": w.commands }))
        .collect()
}

fn norm(s: &str) -> String {
    fold(&s.replace('\\', "/"))
}

/// The version folders of `install_dir` that `command` names (folded for comparing).
pub(crate) fn folders_named(command: &str, install_dir: &Path) -> HashSet<String> {
    // Commands name binaries by absolute path, so a relative `install_dir` is resolved first.
    let install_dir =
        std::path::absolute(install_dir).unwrap_or_else(|_| install_dir.to_path_buf());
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

/// The statusLine and hook commands of a settings file that run a binary of `install_dir`; empty
/// when the file is missing or does not parse.
fn commands_in_settings(file: &Path, install_dir: &Path) -> Vec<String> {
    let Ok(bytes) = std::fs::read(file) else {
        return Vec::new();
    };
    let Ok(settings) = serde_json::from_slice::<Value>(&bytes) else {
        return Vec::new();
    };
    let mut commands = Vec::new();
    if let Some(sl) = settings.get("statusLine") {
        collect_commands(sl, &mut commands);
    }
    if let Some(hooks) = settings.get("hooks") {
        collect_commands(hooks, &mut commands);
    }
    commands.retain(|c| !folders_named(c, install_dir).is_empty());
    commands
}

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
    /// The target was already current, or became current when an earlier switch cut short was
    /// settled; the settings were not written.
    AlreadyCurrent,
    /// The settings now name the target, and the record says so.
    Done,
}

/// Moves `install_dir` to the version folder `target`, under the install lock: checks that the
/// install directory, its `bin` folder and the target folder are private to this user, marks the
/// record pending together with `planned`, the commands it is about to write into each settings
/// file (so a crash after the settings write can tell what this install wrote), lets
/// `write_settings` write the settings and return what it wrote,
/// then marks the target current and the old current previous. A switch an earlier one left
/// pending is settled first, as [`reconcile`] would. A failed check stops the switch before
/// anything is written. When `write_settings` fails the record stays pending, and the next
/// [`reconcile`] settles it from what the settings hold. `write_settings` writes only settings
/// that still hold the commands the record it is given says this install wrote; otherwise it
/// returns the wiring unchanged and writes nothing, because another install owns them.
pub fn switch(
    install_dir: &Path,
    target: &str,
    planned: &[Wiring],
    write_settings: impl FnOnce(&Record) -> io::Result<Vec<Wiring>>,
) -> io::Result<Switched> {
    if !is_folder_name(target) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a version folder is one plain name",
        ));
    }
    let _lock = InstallLock::acquire(install_dir, LOCK_WAIT)?;
    let bin = install_dir.join(BIN_DIR);
    for dir in [install_dir, bin.as_path(), bin.join(target).as_path()] {
        check_owner_only(dir)?;
    }
    let mut record = Record::try_read(install_dir)?;
    let left_pending = record.pending.is_some();
    if left_pending {
        settle(install_dir, &mut record);
    }
    if record.current.as_deref() == Some(target) {
        if left_pending {
            record.write(install_dir)?;
        }
        return Ok(Switched::AlreadyCurrent);
    }
    record.pending = Some(target.to_string());
    record.planned = planned.to_vec();
    for wiring in planned {
        if !record.settings.iter().any(|w| w.file == wiring.file) {
            record.settings.push(Wiring {
                file: wiring.file.clone(),
                commands: Vec::new(),
            });
        }
    }
    record.write(install_dir)?;
    record.settings = write_settings(&record)?;
    record.promote(target.to_string());
    record.write(install_dir)?;
    Ok(Switched::Done)
}

/// Settles a record a switch left pending, under the install lock: when a recorded settings file
/// names the pending folder, the switch reached the settings and the pending folder becomes
/// current; otherwise the switch never got that far and the pending mark is dropped. Returns the
/// record as it stands afterwards.
pub fn reconcile(install_dir: &Path) -> io::Result<Record> {
    // Nearly every start finds nothing pending; it reads the record without waiting for a writer
    // (the record is replaced whole, never written in place).
    let unlocked = Record::try_read(install_dir)?;
    if unlocked.pending.is_none() {
        return Ok(unlocked);
    }
    let _lock = InstallLock::acquire(install_dir, LOCK_WAIT)?;
    let mut record = Record::try_read(install_dir)?;
    if record.pending.is_some() {
        settle(install_dir, &mut record);
        record.write(install_dir)?;
    }
    Ok(record)
}

/// Settles a pending mark in `record` (the caller holds the install lock). A settings file that
/// still holds every command the switch planned for it was written by that switch: when any
/// file was, the pending folder becomes current and each such file's wiring becomes the planned
/// one. Files that do not hold their plan keep what was recorded, so a file another install took
/// over, wholly or in part, never reads as this install's own. When no file holds its plan, the
/// switch never got that far and the pending mark is dropped.
fn settle(install_dir: &Path, record: &mut Record) {
    let Some(pending) = record.pending.take() else {
        return;
    };
    let planned = std::mem::take(&mut record.planned);
    let written: Vec<Wiring> = planned
        .into_iter()
        .filter(|plan| {
            let held = commands_in_settings(&plan.file, install_dir);
            !plan.commands.is_empty() && plan.commands.iter().all(|c| held.contains(c))
        })
        .collect();
    if written.is_empty() {
        return;
    }
    for plan in written {
        match record.settings.iter_mut().find(|w| w.file == plan.file) {
            Some(wiring) => *wiring = plan,
            None => record.settings.push(plan),
        }
    }
    record.promote(pending);
}

/// Whether `name` is one plain path component: no separator, not `.` or `..`.
fn is_folder_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', ':'])
}

/// One garbage-collection pass over `install_dir` under its install lock: keeps every folder the
/// record names and every folder a recorded settings file runs right now (whoever owns the file),
/// and removes the rest that have not been used for the retirement age.
pub fn collect(install_dir: &Path, now: SystemTime) -> io::Result<Vec<String>> {
    let lock = InstallLock::acquire(install_dir, LOCK_WAIT)?;
    let install_dir = lock.install_dir();
    let record = Record::try_read(install_dir)?;
    let mut keep = record.folders_in_use(install_dir);
    for wiring in record.settings.iter().chain(&record.planned) {
        for command in commands_in_settings(&wiring.file, install_dir) {
            keep.extend(folders_named(&command, install_dir));
        }
    }
    super::folders::collect_garbage(&lock, &keep, now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relative_install_dir_matches_commands_that_name_it_absolutely() {
        let here = std::env::current_dir().unwrap();
        let exe = here.join(BIN_DIR).join("v2").join("claude-game-bar.exe");
        let command = format!("\"{}\" tick", exe.display());
        let expected: HashSet<String> = [fold("v2")].into_iter().collect();
        assert_eq!(folders_named(&command, Path::new(".")), expected);
        assert_eq!(folders_named(&command, &here), expected);
    }
}
