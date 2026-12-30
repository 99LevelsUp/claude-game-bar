//! A skin's variables on disk: `vars.luau` in the skin's data folder, one table literal that every
//! session of the skin shares and its user may edit.
//!
//! The file holds the variables and nothing else. A session says what it last saw of the file and
//! what it changed since; [`VarsStore::exchange`] reads the file, puts the changes in by the rule of
//! [`merge_vars`], and says what the file has then. It writes under the lock beside the file, after
//! reading it again there.
//!
//! A file that cannot be read is never touched. That, and a file that is gone, count only when two
//! looks in a row find them: an editor may be in the middle of saving.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gamebar_core::lua::{
    Changes, Literal, Merged, Over, Stored, VARS_ENTRIES, VARS_LEVELS, VARS_SIZE, merge_vars,
    parse, vars_over, vars_text,
};

use crate::files::write_atomic_bytes;
use crate::fsx::read_file;
use crate::lock::FileLock;

const FILE: &str = "vars.luau";
const LOCK: &str = "vars.lock";
/// How long a save waits for another process; after that the next save does it.
const WAIT: Duration = Duration::from_millis(50);
/// How long a deletion waits for one that saves.
const FORGET: Duration = Duration::from_secs(1);
/// The time between the two looks of a session that starts.
const AGAIN: Duration = Duration::from_millis(20);

/// What came of an exchange.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answer {
    /// The file as it is now; as the session last saw it when nobody can tell.
    pub file: Arc<Stored>,
    /// What the file is with the changes, and those there is no room for.
    pub merged: Merged,
    /// Why nothing is read or saved, once for as long as it lasts.
    pub warning: Option<String>,
    pub has_written: bool,
    /// Whether the file has every change there is room for.
    pub is_done: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Odd {
    Missing,
    Unreadable,
}

/// The file of one skin's variables, as this process sees it.
pub struct VarsStore {
    dir: PathBuf,
    /// What was last read or written, and what it says.
    last: Option<(Vec<u8>, Arc<Stored>)>,
    /// Whether there was a file when it was last certain.
    is_there: bool,
    /// What was wrong at the last looks, and how many they were.
    odd: Option<(Odd, u32)>,
    warned: Option<String>,
}

fn stored(text: &[u8]) -> Result<Stored, String> {
    if text.len() > VARS_SIZE {
        return Err(format!("it is over {VARS_SIZE} bytes"));
    }
    let Literal::Table(vars) = parse(text, VARS_LEVELS + 1, VARS_ENTRIES)? else {
        return Err("it is no table".into());
    };
    match vars_over(&vars) {
        None => Ok(vars),
        Some(Over::Bytes) => Err(format!("it would be over {}", Over::Bytes)),
        Some(Over::Entries) => Err(format!("it has over {}", Over::Entries)),
    }
}

/// Deletes the data folder `dir` of a skin. A session that saves something meanwhile makes it anew.
pub fn delete(dir: &Path) -> io::Result<()> {
    {
        let _lock = FileLock::acquire(&dir.join(LOCK), FORGET)?;
        match fs::remove_file(dir.join(FILE)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    // Another process can still have the lock's file open; that one holds nothing.
    let gone = fs::remove_dir_all(dir);
    let is_left = |entry: io::Result<fs::DirEntry>| entry.map_or(true, |e| e.file_name() != LOCK);
    match fs::read_dir(dir).map(|mut left| left.any(is_left)) {
        Ok(true) => gone,
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// What a session that saw `base` and has `changes` finds in `file`.
fn answer(base: &Stored, changes: &Changes, file: Arc<Stored>) -> Answer {
    let merged = merge_vars(base, changes, &file);
    Answer {
        is_done: merged.vars == *file,
        file,
        merged,
        ..Answer::default()
    }
}

impl VarsStore {
    /// The variables in `dir`, the skin's data folder, which need not exist; with their values and
    /// what is wrong with the file.
    pub fn open(dir: PathBuf) -> (Self, Arc<Stored>, Option<String>) {
        let mut store = VarsStore {
            dir,
            last: None,
            is_there: false,
            odd: None,
            warned: None,
        };
        let read = store.read().or_else(|_| {
            std::thread::sleep(AGAIN);
            store.read()
        });
        match read {
            Ok(file) => (store, file.unwrap_or_default(), None),
            Err(why) => {
                store.odd = Some((Odd::Unreadable, 2));
                let warning = store.warn("used", &why);
                (store, Arc::default(), warning)
            }
        }
    }

    fn warn(&mut self, what: &str, why: &str) -> Option<String> {
        let path = self.dir.join(FILE);
        let warning = format!("{} is not {what}: {why}", path.display());
        let is_new = self.warned.as_ref() != Some(&warning);
        self.warned = Some(warning.clone());
        is_new.then_some(warning)
    }

    /// The variables in the file, None when there is no file.
    fn read(&mut self) -> Result<Option<Arc<Stored>>, String> {
        let text = match read_file(&self.dir.join(FILE), VARS_SIZE) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        let known = self.last.as_ref().filter(|(last, _)| *last == text);
        let vars = match known {
            Some((_, vars)) => vars.clone(),
            None => Arc::new(stored(&text)?),
        };
        self.last = Some((text, vars.clone()));
        self.is_there = true;
        Ok(Some(vars))
    }

    /// The file as it is now. An error is that nobody can tell, with a warning when that is new. Only
    /// a look that `is_counted` makes what is wrong older.
    fn look(&mut self, is_counted: bool) -> Result<Arc<Stored>, Option<String>> {
        let (odd, why) = match self.read() {
            Ok(Some(vars)) => {
                self.odd = None;
                return Ok(vars);
            }
            Ok(None) if !self.is_there => {
                self.odd = None;
                return Ok(Arc::default());
            }
            Ok(None) => (Odd::Missing, None),
            Err(why) => (Odd::Unreadable, Some(why)),
        };
        let looks = match self.odd {
            Some((last, looks)) if last == odd => looks + u32::from(is_counted),
            _ => 1,
        };
        self.odd = Some((odd, looks));
        match why {
            _ if looks < 2 => Err(None),
            None => {
                self.is_there = false;
                Ok(Arc::default())
            }
            Some(why) => Err(self.warn("used", &why)),
        }
    }

    /// What is in the file now; None when nobody can tell.
    pub fn now(&mut self) -> Option<Arc<Stored>> {
        self.look(true).ok()
    }

    /// Puts `changes` to `base` into the file, when it `can_write`, and finds what others changed.
    pub fn exchange(&mut self, base: &Arc<Stored>, changes: &Changes, can_write: bool) -> Answer {
        let file = match self.look(true) {
            Ok(file) => file,
            Err(warning) => {
                return Answer {
                    warning,
                    is_done: false,
                    ..answer(base, changes, base.clone())
                };
            }
        };
        let mut found = answer(base, changes, file);
        if !found.is_done && can_write {
            match self.write(base, changes) {
                Ok(written) => found = written.unwrap_or(found),
                Err(why) => found.warning = self.warn("written", &why),
            }
        }
        if found.is_done {
            self.warned = None;
        }
        found
    }

    /// Writes the file with `changes`; None when another process has the lock, or nobody can
    /// tell what is in the file.
    fn write(&mut self, base: &Stored, changes: &Changes) -> Result<Option<Answer>, String> {
        fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let _lock = match FileLock::acquire(&self.dir.join(LOCK), WAIT) {
            Ok(lock) => lock,
            Err(e) if e.kind() == io::ErrorKind::TimedOut => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        let Ok(file) = self.look(false) else {
            return Ok(None);
        };
        let mut found = answer(base, changes, file);
        if !found.is_done {
            let text = vars_text(&found.merged.vars).into_bytes();
            write_atomic_bytes(&self.dir.join(FILE), &text).map_err(|e| e.to_string())?;
            found.file = Arc::new(found.merged.vars.clone());
            found.has_written = true;
            found.is_done = true;
            self.odd = None;
            self.is_there = true;
            self.last = Some((text, found.file.clone()));
        }
        Ok(Some(found))
    }
}
