//! A skin's variables on disk: `vars.luau` in the skin's data folder, a table literal that every
//! session of the skin shares and its user may edit.
//!
//! The file holds the values and when each was last changed, in milliseconds since the epoch:
//! `{ values = { … }, changed = { … } }`. A removed variable stays in `changed` for 30 days, so an
//! older change that another process still holds cannot bring it back; when the file or `changed` is
//! full, the oldest ones are forgotten sooner, no more of them than must be. A save reads the file again
//! under the lock beside it and puts in only what this process changed, and of that only what is
//! newer than the file's. A value that moved while its time did not was edited by hand, at the
//! time the file was written.
//!
//! A file that is no such literal is never touched. A time in it that is no number counts as none.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::PathBuf;
use std::time::{Duration, UNIX_EPOCH};

use gamebar_core::lua::{Edit, Key, Literal, VARS_ENTRIES, VARS_LEVELS, VARS_SIZE, parse};

use crate::assets::write_atomic_bytes;
use crate::lock::FileLock;

const FILE: &str = "vars.luau";
const LOCK: &str = "vars.lock";
/// How long a save waits for another process; after that the next save does it.
const WAIT: Duration = Duration::from_millis(50);
/// How long a removed variable is remembered, in milliseconds.
const REMEMBERED: f64 = 30.0 * 24.0 * 3600.0 * 1000.0;

/// The time on two clocks, in seconds: that of the frames and that since the epoch.
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    pub now: f64,
    pub unix: f64,
}

/// One variable in the file.
#[derive(Clone, Debug)]
struct Entry {
    /// None when it was removed.
    value: Option<Literal>,
    /// The time that the file names.
    named: Option<f64>,
    /// When it really changed.
    at: f64,
}

type Entries = BTreeMap<Key, Entry>;

/// Variables that changed, a removed one as None.
pub type Changes = BTreeMap<Key, Option<Literal>>;

/// What a save brought.
#[derive(Debug, Default, PartialEq)]
pub struct Saved {
    /// What other processes, or the user, changed since the last save.
    pub taken: Changes,
    /// Why nothing is saved, once for as long as it lasts.
    pub warning: Option<String>,
}

/// The variables of one skin as this process shares them.
pub struct VarsStore {
    dir: PathBuf,
    /// The file as it was last read or written.
    seen: Entries,
    /// What is not saved yet, with its time.
    pending: BTreeMap<Key, (Option<Literal>, f64)>,
    warned: Option<String>,
    /// Whether the skin started without the file, which could not be read.
    is_unread: bool,
}

/// The two tables of the file.
type Tables = [BTreeMap<Key, Literal>; 2];

/// How many entries variables with these values have, each itself one.
fn count<'a>(values: impl Iterator<Item = &'a Literal>) -> usize {
    values.map(|value| 1 + value.entries()).sum()
}

fn tables(text: &[u8]) -> Result<Tables, String> {
    let wrong = || "it is not { values = { ... }, changed = { ... } }".to_owned();
    // `changed` has an entry for each variable and each removed one, as many at most.
    let Literal::Table(mut all) = parse(text, VARS_LEVELS + 2, 2 * VARS_ENTRIES + 2)? else {
        return Err(wrong());
    };
    let mut table = |name: &str| match all.remove(&Key::from(name)) {
        None => Ok(BTreeMap::new()),
        Some(Literal::Table(entries)) => Ok(entries),
        Some(_) => Err(wrong()),
    };
    let tables = [table("values")?, table("changed")?];
    if !all.is_empty() {
        return Err(wrong());
    }
    if count(tables[0].values()) > VARS_ENTRIES {
        return Err(format!("its values have over {VARS_ENTRIES} entries"));
    }
    Ok(tables)
}

impl VarsStore {
    /// The variables in `dir`, the skin's data folder, which need not exist; with their values and
    /// what is wrong with the file.
    pub fn open(dir: PathBuf, clock: Clock) -> (Self, BTreeMap<Key, Literal>, Option<String>) {
        let mut store = VarsStore {
            dir,
            seen: Entries::new(),
            pending: BTreeMap::new(),
            warned: None,
            is_unread: false,
        };
        let warning = match store.read(clock.unix * 1000.0) {
            Ok(entries) => {
                store.seen = entries;
                None
            }
            Err(why) => {
                store.is_unread = true;
                store.warn(why)
            }
        };
        let values = store.seen.iter();
        let values = values.filter_map(|(key, e)| Some((key.clone(), e.value.clone()?)));
        let values = values.collect();
        (store, values, warning)
    }

    /// Saves `edits` and what could not be saved before, and finds what others changed.
    pub fn save(&mut self, edits: Vec<Edit>, clock: Clock) -> Saved {
        for edit in edits {
            // It came and went before anyone else could see it. Kept, such ones would pile up for as
            // long as the file cannot be written.
            if edit.value.is_none() && !self.seen.contains_key(&edit.key) {
                self.pending.remove(&edit.key);
                continue;
            }
            let at = (clock.unix - (clock.now - edit.at)) * 1000.0;
            self.pending.insert(edit.key, (edit.value, at.round()));
        }
        trim(&mut self.pending, true);
        trim(&mut self.pending, false);
        let found = self.exchange((clock.unix * 1000.0).round());
        let (taken, why) = found.unwrap_or_else(|why| (BTreeMap::new(), Some(why)));
        if why.is_none() {
            self.warned = None;
        }
        Saved {
            taken,
            warning: why.and_then(|why| self.warn(why)),
        }
    }

    fn warn(&mut self, why: String) -> Option<String> {
        let warning = format!("{} is not used: {why}", self.dir.join(FILE).display());
        let is_new = self.warned.as_ref() != Some(&warning);
        self.warned = Some(warning.clone());
        is_new.then_some(warning)
    }

    /// The file's entries at `now`, none when there is no file.
    fn read(&self, now: f64) -> Result<Entries, String> {
        let file = match File::open(self.dir.join(FILE)) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Entries::new()),
            Err(e) => return Err(e.to_string()),
        };
        let written = file.metadata().and_then(|m| m.modified());
        let written = written.ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok());
        let written = written.map_or(now, |t| (t.as_secs_f64() * 1000.0).round());
        let mut text = Vec::new();
        file.take(VARS_SIZE as u64 + 1)
            .read_to_end(&mut text)
            .map_err(|e| e.to_string())?;
        if text.len() > VARS_SIZE {
            return Err(format!("it is over {VARS_SIZE} bytes"));
        }
        let [mut values, times] = tables(&text)?;
        let keys: BTreeSet<Key> = values.keys().chain(times.keys()).cloned().collect();
        // A variable that is gone without a time was removed by hand.
        let is_removed = |(key, e): &(&Key, &Entry)| {
            !keys.contains(key) && (e.value.is_some() || e.named.is_none())
        };
        let removed = self.seen.iter().filter(is_removed).map(|(key, seen)| {
            let is_new = seen.value.is_some();
            let entry = Entry {
                value: None,
                named: None,
                at: if is_new { written.min(now) } else { seen.at },
            };
            (key.clone(), entry)
        });
        let mut entries: Entries = removed.collect();
        // A process that only reads would remember ever more of them.
        entries.retain(|_, e| now - e.at < REMEMBERED);
        let lines = entries.iter().map(|(key, e)| removal(key, e.at).len());
        let size = lines.sum();
        forget(&mut entries, size);
        entries.extend(keys.into_iter().map(|key| {
            let value = values.remove(&key);
            let named = match times.get(&key) {
                Some(Literal::Number(at)) => Some(*at),
                _ => None,
            };
            let at = match self.seen.get(&key) {
                Some(seen) if seen.named == named && seen.value == value => seen.at,
                Some(seen) if seen.named == named => written,
                _ => named.unwrap_or(written),
            };
            // A time still to come would win over every change until then.
            let at = at.min(now);
            (key, Entry { value, named, at })
        }));
        Ok(entries)
    }

    /// Puts what is pending into the file. Returns what is new in it, and why it could not be
    /// written.
    fn exchange(&mut self, now: f64) -> Result<(Changes, Option<String>), String> {
        let _lock = if self.pending.is_empty() {
            None
        } else {
            fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
            match FileLock::acquire(&self.dir.join(LOCK), WAIT) {
                Ok(lock) => Some(lock),
                Err(e) if e.kind() == io::ErrorKind::TimedOut => return Ok(Default::default()),
                Err(e) => return Err(e.to_string()),
            }
        };
        let found = self.read(now)?;
        if std::mem::take(&mut self.is_unread) {
            // The script changed these without knowing what they were.
            let is_there = |key: &Key| found.get(key).is_some_and(|e| e.value.is_some());
            self.pending.retain(|key, _| !is_there(key));
        }
        let mut taken = BTreeMap::new();
        for (key, entry) in &found {
            let own = self.pending.get(key);
            if own.is_some_and(|(_, at)| *at < entry.at) {
                self.pending.remove(key);
                taken.insert(key.clone(), entry.value.clone());
            } else if own.is_none() && self.seen.get(key).map(|e| &e.value) != Some(&entry.value) {
                taken.insert(key.clone(), entry.value.clone());
            }
        }
        let gone = self.seen.iter().filter(|(key, entry)| {
            entry.value.is_some() && !found.contains_key(key) && !self.pending.contains_key(key)
        });
        taken.extend(gone.map(|(key, _)| (key.clone(), None)));

        self.seen = found;
        if !self.pending.is_empty() {
            let mut entries = self.seen.clone();
            for (key, (value, at)) in &self.pending {
                let entry = Entry {
                    value: value.clone(),
                    named: None,
                    at: *at,
                };
                entries.insert(key.clone(), entry);
            }
            entries.retain(|_, e| e.value.is_some() || now - e.at < REMEMBERED);
            for entry in entries.values_mut() {
                entry.named = Some(entry.at);
            }
            if let Err(why) = self.write(&mut entries) {
                return Ok((taken, Some(why)));
            }
            self.pending.clear();
            self.seen = entries;
        }
        Ok((taken, None))
    }

    /// Replaces the file by one with `entries`, without the oldest removed ones if there would be too
    /// much in it.
    fn write(&self, entries: &mut Entries) -> Result<(), String> {
        if count(entries.values().filter_map(|e| e.value.as_ref())) > VARS_ENTRIES {
            return Err(format!("its values would have over {VARS_ENTRIES} entries"));
        }
        let mut text = written(entries);
        if text.len() > VARS_SIZE || entries.len() > VARS_ENTRIES {
            if forget(entries, text.len()) > VARS_SIZE {
                return Err(format!("it would be over {VARS_SIZE} bytes"));
            }
            text = written(entries);
        }
        write_atomic_bytes(&self.dir.join(FILE), text.as_bytes()).map_err(|e| e.to_string())
    }
}

/// Takes the oldest removed ones out of `entries`, which take `size` bytes, until there are not too
/// many bytes and entries or none is left. Returns the bytes then.
fn forget(entries: &mut Entries, mut size: usize) -> usize {
    let is_enough = |size, entries: &Entries| size <= VARS_SIZE && entries.len() <= VARS_ENTRIES;
    if is_enough(size, entries) {
        return size;
    }
    let removed = entries.iter().filter(|(_, e)| e.value.is_none());
    let mut removed: Vec<_> = removed.map(|(key, e)| (e.at, key.clone())).collect();
    removed.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (at, key) in removed {
        if is_enough(size, entries) {
            break;
        }
        size -= removal(&key, at).len();
        entries.remove(&key);
    }
    size
}

/// Takes the oldest out of what waits to be saved, of the removals or of the values, until there is
/// not more of them than the file may hold. What the script still has always fits.
fn trim(pending: &mut BTreeMap<Key, (Option<Literal>, f64)>, are_removals: bool) {
    let one = |(key, (value, at)): (&Key, &(Option<Literal>, f64))| {
        let (length, entries) = value
            .as_ref()
            .map_or((0, 0), |value| (value.write().len(), value.entries()));
        let is_it = value.is_none() == are_removals;
        is_it.then(|| (*at, key.clone(), key.write().len() + length, 1 + entries))
    };
    let mut all: Vec<_> = pending.iter().filter_map(one).collect();
    all.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (mut size, mut count) = (0, 0);
    for (_, key, length, entries) in all {
        size += length;
        count += entries;
        if size > VARS_SIZE || count > VARS_ENTRIES {
            pending.remove(&key);
        }
    }
}

/// The line of a removed variable.
fn removal(key: &Key, at: f64) -> String {
    line(key, &Literal::Number(at))
}

/// An entry of one of the two tables. Its key is always there, so no line depends on another.
fn line(key: &Key, value: &Literal) -> String {
    format!("\t\t{} = {},\n", key.write(), value.write())
}

fn written(entries: &Entries) -> String {
    let times = entries.iter();
    let times = times.filter_map(|(key, e)| Some(line(key, &Literal::Number(e.named?))));
    let values = entries.iter();
    let values = values.filter_map(|(key, e)| Some(line(key, e.value.as_ref()?)));
    let (times, values): (String, String) = (times.collect(), values.collect());
    format!("{{\n\tchanged = {{\n{times}\t}},\n\tvalues = {{\n{values}\t}},\n}}\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_waits_for_a_file_that_cannot_be_written_has_a_limit() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join(FILE), "broken").unwrap();
        let clock = |now| Clock {
            now,
            unix: 1.8e9 + now,
        };
        let mut store = VarsStore::open(tmp.path().into(), clock(0.0)).0;
        let mut save = |keys: std::ops::Range<i64>, value: Option<Literal>, at: f64| {
            let edit = |n: i64| Edit {
                key: Key::Index(n),
                value: value.clone(),
                at: at + n as f64 / 1e6,
            };
            store.save(keys.map(edit).collect(), clock(at + 1.0));
            let keys = store.pending.keys();
            keys.map(|k| k.to_string()).collect::<Vec<_>>().join(" ")
        };
        let text = |length| Some(Literal::Text(vec![b'x'; length]));
        save(1..2, text(900_000), 1.0);
        assert_eq!(save(2..3, text(100_000), 2.0), "[1] [2]");
        assert_eq!(save(3..4, text(800_000), 3.0), "[2] [3]");
        let list = |n| {
            Some(Literal::Table(
                (1..=n)
                    .map(|n| (Key::Index(n), Literal::Flag(true)))
                    .collect(),
            ))
        };
        assert_eq!(save(4..5, list(9_997), 4.0), "[2] [3] [4]");
        assert_eq!(save(5..6, list(1), 5.0), "[4] [5]");
        let left = VARS_ENTRIES as i64;
        store.seen = (1..=left + 5)
            .map(|n| {
                (
                    Key::Index(n),
                    Entry {
                        value: text(1),
                        named: None,
                        at: 0.0,
                    },
                )
            })
            .collect();
        let gone = |n: i64| Edit {
            key: Key::Index(n),
            value: None,
            at: 6.0 + n as f64 / 1e3,
        };
        store.save((1..=left + 5).map(gone).collect(), clock(20.0));
        assert_eq!(store.pending.len(), VARS_ENTRIES);
        let is_there = |n| store.pending.contains_key(&Key::Index(n));
        assert!(!is_there(5) && is_there(6));
    }

    #[test]
    fn a_process_that_only_reads_remembers_so_many_removals() {
        let tmp = tempfile::tempdir().unwrap();
        let clock = |now| Clock {
            now,
            unix: 1.8e9 + now,
        };
        let write = |generation: usize, at: f64| {
            let keys = (1..=4000).map(|n| format!("[{}] = 1,", (9 - generation) * 4000 + n));
            let text = format!("{{ values = {{ {} }} }}", keys.collect::<String>());
            fs::write(tmp.path().join(FILE), text).unwrap();
            let file = File::options().write(true).open(tmp.path().join(FILE));
            let at = UNIX_EPOCH + Duration::from_secs_f64(1.8e9 + at);
            file.unwrap().set_modified(at).unwrap();
        };
        write(0, 0.0);
        let mut store = VarsStore::open(tmp.path().into(), clock(0.0)).0;
        for n in 1..=4 {
            write(n, n as f64);
            let saved = store.save(Vec::new(), clock(n as f64));
            assert_eq!((saved.taken.len(), saved.warning), (8000, None));
        }
        assert_eq!(store.seen.len(), 4000 + VARS_ENTRIES);
        let is_there = |key| store.seen.contains_key(&Key::Index(key));
        assert!(!is_there(36_001) && is_there(24_001), "the oldest go first");
        // After a month none is left.
        store.save(Vec::new(), clock(31.0 * 24.0 * 3600.0));
        assert_eq!(store.seen.len(), 4000);
    }
}
