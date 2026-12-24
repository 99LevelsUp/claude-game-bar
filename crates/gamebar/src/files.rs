//! Small files that a reader never sees half written.

use std::fs::{self, File};
use std::hash::{BuildHasher, RandomState};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

/// 16 hexadecimal digits for a name that nobody can know before.
pub(crate) fn unguessable() -> String {
    format!("{:016x}", RandomState::new().hash_one(std::process::id()))
}

/// Where a file is written before it takes the place of `file`.
pub(crate) fn temporary(file: &Path) -> PathBuf {
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", unguessable()));
    tmp.into()
}

/// Writes `text` to `file` through a temporary file beside it.
pub(crate) fn write_atomic(file: &Path, text: &str) -> io::Result<()> {
    write_atomic_bytes(file, text.as_bytes())
}

/// [`write_atomic`] for bytes. The temporary file has a name that nobody can know before and is
/// made new, so nothing is written through a link or over a file that was there. Writers on several
/// threads take turns, for on Windows two that replace a file at once can fail.
pub(crate) fn write_atomic_bytes(file: &Path, bytes: &[u8]) -> io::Result<()> {
    static WRITING: Mutex<()> = Mutex::new(());
    let _turn = WRITING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let tmp = temporary(file);
    let mut new = File::create_new(&tmp)?;
    let written = new.write_all(bytes);
    // Windows renames no file that is open.
    drop(new);
    let result = written.and_then(|()| fs::rename(&tmp, file));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Renames a folder. On Windows that fails while anybody has a file in it open, which is mostly over
/// at once.
pub(crate) fn rename(from: &Path, to: &Path) -> io::Result<()> {
    for _ in 0..5 {
        if fs::rename(from, to).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    fs::rename(from, to)
}
