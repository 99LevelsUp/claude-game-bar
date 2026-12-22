//! The writer of the account's shared rate file: a thread of its own, so no frame waits for the
//! file's lock or for a write.
//!
//! A render hands its update over ([`RatesWriter::update`]) and goes on. The thread takes the
//! file's lock ([`FileLock`] on `<path>.lock`, a sibling that is never deleted), reads the file,
//! applies every pending update in the order they came and writes the result at once. An update
//! that could not be written stays pending, with the times its readings changed at, and is tried
//! again every [`RETRY`] until it lands, also when the session stays idle. Two things end that: more
//! than [`MAX_PENDING`] updates waiting, and the end of the process, which tries once more.
//!
//! What is pending belongs to the file as this process sees it: [`RatesWriter::read`] gives the
//! file with the pending updates applied. So the next render finds its reading in place, draws it
//! and hands over nothing new.

use std::io;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use gamebar_core::host::{SharedUpdate, Updated};
use gamebar_core::metrics::ratelimits::UNREAD_KEEP;

use crate::lock::FileLock;

/// How long one try waits for another process's lock. The write it waits for is one small file, so
/// the lock is held for a few milliseconds.
const LOCK_WAIT: Duration = Duration::from_millis(50);

/// How often a pending update is tried again.
const RETRY: Duration = Duration::from_secs(1);

/// The most updates kept pending; past that the oldest goes. An update is made only when a reading
/// changed, so this many are pending only where the file cannot be written at all.
const MAX_PENDING: usize = 64;

/// An update of the file at a path, not yet written.
type Pending = (String, Arc<dyn SharedUpdate>);

#[derive(Default)]
struct State {
    pending: Vec<Pending>,
    /// An update came since the thread last looked.
    is_new: bool,
    /// The process ends: one last try, then the thread does too.
    is_over: bool,
    /// Started with the first update.
    thread: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The writer. Dropping it tries what is pending once more and waits for that try.
#[derive(Default)]
pub struct RatesWriter {
    shared: Arc<Shared>,
}

impl RatesWriter {
    pub fn new() -> RatesWriter {
        RatesWriter::default()
    }

    /// Hands `update` of the file at `path` over to the thread. An error means the thread could not
    /// be started; the update is dropped then.
    pub fn update(&self, path: &str, update: Arc<dyn SharedUpdate>) -> io::Result<()> {
        let mut state = self.shared.lock();
        if state.thread.is_none() {
            let shared = Arc::clone(&self.shared);
            let thread = std::thread::Builder::new()
                .name("gamebar-rates".into())
                .spawn(move || write_pending(&shared))?;
            state.thread = Some(thread);
        }
        if state.pending.len() == MAX_PENDING {
            state.pending.remove(0);
        }
        state.pending.push((path.to_owned(), update));
        state.is_new = true;
        self.shared.wake.notify_one();
        Ok(())
    }

    /// The file at `path` with this process's pending updates applied.
    pub fn read(&self, path: &str) -> io::Result<Vec<u8>> {
        // Taken before the file is read: an update that lands in between is then in both,
        // which at most counts a climb twice in this one frame while sharing is off. The other way
        // round it could be in neither, and the reading would be handed over again.
        let pending = of_path(&self.shared.lock().pending, path);
        let mut bytes = read_file(path)?;
        for update in &pending {
            if let Updated::Write(b) = update.apply(bytes.as_deref(), false) {
                bytes = Some(b);
            }
        }
        bytes.ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
    }
}

impl Drop for RatesWriter {
    fn drop(&mut self) {
        let thread = {
            let mut state = self.shared.lock();
            state.is_over = true;
            self.shared.wake.notify_one();
            state.thread.take()
        };
        if let Some(t) = thread {
            let _ = t.join();
        }
    }
}

/// The updates of the file at `path`, in the order they came.
fn of_path(pending: &[Pending], path: &str) -> Vec<Arc<dyn SharedUpdate>> {
    pending
        .iter()
        .filter(|(p, _)| p == path)
        .map(|(_, u)| Arc::clone(u))
        .collect()
}

/// The thread: writes what is pending as it comes, and tries again what did not land.
fn write_pending(shared: &Shared) {
    let mut state = shared.lock();
    loop {
        state = shared
            .wake
            .wait_while(state, |s| s.pending.is_empty() && !s.is_over)
            .unwrap_or_else(PoisonError::into_inner);
        let is_last = state.is_over;
        state.is_new = false;
        let batch = state.pending.clone();
        drop(state);
        let mut paths: Vec<&String> = batch.iter().map(|(p, _)| p).collect();
        paths.sort();
        paths.dedup();
        let landed: Vec<&String> = paths
            .into_iter()
            .filter(|path| write(path, &of_path(&batch, path)).is_ok_and(|landed| landed))
            .collect();
        state = shared.lock();
        state.pending.retain(|(path, update)| {
            !(landed.contains(&path) && batch.iter().any(|(_, u)| Arc::ptr_eq(u, update)))
        });
        if is_last {
            return;
        }
        if !state.pending.is_empty() {
            state = shared
                .wake
                .wait_timeout_while(state, RETRY, |s| !s.is_new && !s.is_over)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

/// Applies `updates` to the file at `path` under its lock; whether they landed.
fn write(path: &str, updates: &[Arc<dyn SharedUpdate>]) -> io::Result<bool> {
    let _lock = FileLock::acquire(Path::new(&format!("{path}.lock")), LOCK_WAIT)?;
    let mut bytes = read_file(path)?;
    let is_old = is_old(path);
    let mut has_changed = false;
    for update in updates {
        match update.apply(bytes.as_deref(), is_old) {
            Updated::Write(b) => {
                bytes = Some(b);
                has_changed = true;
            }
            Updated::Same => {}
            Updated::Later => return Ok(false),
        }
    }
    if has_changed && let Some(bytes) = bytes {
        crate::assets::write_atomic_bytes(Path::new(path), &bytes)?;
    }
    Ok(true)
}

/// The file's bytes, None when there is no file.
fn read_file(path: &str) -> io::Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Whether the file was last written so long ago that a file that does not parse is a broken one,
/// not one in the middle of a write.
fn is_old(path: &str) -> bool {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .is_ok_and(|t| t.elapsed().is_ok_and(|age| age >= UNREAD_KEEP))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;

    /// Appends its letter to a file that does not hold it yet; a file holding `!` is broken.
    struct Letter(u8);

    impl SharedUpdate for Letter {
        fn apply(&self, current: Option<&[u8]>, may_replace: bool) -> Updated {
            let mut bytes = current.unwrap_or_default().to_vec();
            if bytes.contains(&b'!') {
                if !may_replace {
                    return Updated::Later;
                }
                bytes.clear();
            }
            if bytes.contains(&self.0) {
                return Updated::Same;
            }
            bytes.push(self.0);
            Updated::Write(bytes)
        }
    }

    fn eventually(mut cond: impl FnMut() -> bool) -> bool {
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while std::time::Instant::now() < end {
            if cond() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        cond()
    }

    #[test]
    fn updates_under_a_held_lock_are_read_at_once_and_land_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("shared");
        let path = file.to_string_lossy().into_owned();
        let held =
            FileLock::acquire(Path::new(&format!("{path}.lock")), Duration::from_secs(1)).unwrap();
        let writer = RatesWriter::new();
        assert_eq!(
            writer.read(&path).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        for c in *b"ab" {
            writer.update(&path, Arc::new(Letter(c))).unwrap();
        }
        assert_eq!(writer.read(&path).unwrap(), b"ab");
        std::thread::sleep(LOCK_WAIT * 3);
        assert!(!file.exists(), "nothing is written without the lock");
        // Another process's write is kept, and the pending ones go over it.
        std::fs::write(&file, b"x").unwrap();
        assert_eq!(writer.read(&path).unwrap(), b"xab");
        drop(held);
        assert!(eventually(|| std::fs::read(&file).unwrap() == b"xab"));
        assert!(eventually(|| writer.shared.lock().pending.is_empty()));
    }

    #[test]
    fn dropping_the_writer_writes_what_is_pending() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("shared");
        let writer = RatesWriter::new();
        writer
            .update(&file.to_string_lossy(), Arc::new(Letter(b'a')))
            .unwrap();
        drop(writer);
        assert_eq!(std::fs::read(&file).unwrap(), b"a");
    }

    #[test]
    fn a_broken_file_is_left_alone_until_it_is_old() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("shared");
        let path = file.to_string_lossy().into_owned();
        std::fs::write(&file, b"!").unwrap();
        let updates: [Arc<dyn SharedUpdate>; 1] = [Arc::new(Letter(b'a'))];
        assert!(!write(&path, &updates).unwrap());
        assert_eq!(std::fs::read(&file).unwrap(), b"!");
        let handle = std::fs::OpenOptions::new().write(true).open(&file).unwrap();
        handle
            .set_modified(SystemTime::now() - UNREAD_KEEP * 2)
            .unwrap();
        drop(handle);
        assert!(write(&path, &updates).unwrap());
        assert_eq!(std::fs::read(&file).unwrap(), b"a");
    }

    #[test]
    fn the_oldest_update_goes_when_too_many_are_pending() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shared").to_string_lossy().into_owned();
        let _held =
            FileLock::acquire(Path::new(&format!("{path}.lock")), Duration::from_secs(1)).unwrap();
        let writer = RatesWriter::new();
        for i in 0..=MAX_PENDING {
            writer
                .update(&path, Arc::new(Letter(b'0' + i as u8)))
                .unwrap();
        }
        assert_eq!(writer.shared.lock().pending.len(), MAX_PENDING);
        assert_eq!(writer.read(&path).unwrap()[0], b'1');
    }
}
