//! The install record, `install.json` in the install directory: which version folder is current
//! and which was current before.
//!
//! The record only orders the version folders. A missing or unreadable record leaves the binary
//! working.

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
}

impl Record {
    /// Reads the record of `install_dir`. Missing, unreadable or malformed reads as the empty
    /// record: nothing current.
    pub fn read(install_dir: &Path) -> Record {
        std::fs::read(install_dir.join(RECORD_FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .map(|v| Record::from_json(&v))
            .unwrap_or_default()
    }

    fn from_json(v: &Value) -> Record {
        let text = |key: &str| v.get(key).and_then(Value::as_str).map(str::to_string);
        Record {
            current: text("current"),
            previous: text("previous"),
        }
    }

    /// Writes the record into `install_dir`; a reader never sees it half written.
    pub fn write(&self, install_dir: &Path) -> io::Result<()> {
        let record = json!({ "current": self.current, "previous": self.previous });
        crate::assets::write_atomic(&install_dir.join(RECORD_FILE), &format!("{record:#}\n"))
    }
}
