//! Small files that a reader never sees half written.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::Value;

/// Writes `text` to `file` through a temporary file beside it.
pub(crate) fn write_atomic(file: &Path, text: &str) -> io::Result<()> {
    write_atomic_bytes(file, text.as_bytes())
}

/// [`write_atomic`] for bytes. The temporary file is named for this process (`<file>.<pid>.tmp`),
/// so writers on several threads take turns: two at once would
/// share it and one could publish the other's half-written bytes.
pub(crate) fn write_atomic_bytes(file: &Path, bytes: &[u8]) -> io::Result<()> {
    static WRITING: Mutex<()> = Mutex::new(());
    let _turn = WRITING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let tmp = PathBuf::from(tmp);
    let result = fs::write(&tmp, bytes).and_then(|()| fs::rename(&tmp, file));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// The JSON value in the file at `path`, when it reads and parses.
pub(crate) fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}
