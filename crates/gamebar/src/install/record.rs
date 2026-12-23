//! The install record, `install.json` in the install directory: which version folder is current,
//! which was current before, the highest version there ever was and when old folders were last looked
//! for.
//!
//! A missing or unreadable record leaves the binary working.

use std::fs;
use std::io;
use std::path::Path;

use serde_json::{Value, json};

/// The record file inside an install directory.
pub const RECORD_FILE: &str = "install.json";

/// The install record.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Record {
    /// The version folder that draws.
    pub current: Option<String>,
    /// The folder that was current before it.
    pub previous: Option<String>,
    /// The highest version placed so far: a lower one is placed only when the mod asks for it.
    pub highest: Option<String>,
    /// When old folders were last looked for, in milliseconds since the epoch.
    pub collected: Option<i64>,
}

impl Record {
    /// Reads the record of `install_dir`. Missing, unreadable or malformed reads as the empty
    /// record: nothing current.
    pub fn read(install_dir: &Path) -> Record {
        crate::files::read_json(&install_dir.join(RECORD_FILE))
            .map(|v| Record::from_json(&v))
            .unwrap_or_default()
    }

    /// [`Record::read`] for one who writes it back: what is there but cannot be read now is an
    /// error, so that it is not lost.
    pub fn load(install_dir: &Path) -> io::Result<Record> {
        match fs::read(install_dir.join(RECORD_FILE)) {
            Ok(bytes) => {
                let value = serde_json::from_slice(&bytes);
                Ok(value.map_or_else(|_| Record::default(), |v| Record::from_json(&v)))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Record::default()),
            Err(e) => Err(e),
        }
    }

    fn from_json(v: &Value) -> Record {
        let text = |key: &str| v.get(key).and_then(Value::as_str).map(str::to_string);
        Record {
            current: text("current"),
            previous: text("previous"),
            highest: text("highest"),
            collected: v.get("collected").and_then(Value::as_i64),
        }
    }

    /// Writes the record into `install_dir`; a reader never sees it half written.
    pub fn write(&self, install_dir: &Path) -> io::Result<()> {
        let record = json!({
            "current": self.current,
            "previous": self.previous,
            "highest": self.highest,
            "collected": self.collected,
        });
        crate::files::write_atomic(&install_dir.join(RECORD_FILE), &format!("{record:#}\n"))
    }
}
