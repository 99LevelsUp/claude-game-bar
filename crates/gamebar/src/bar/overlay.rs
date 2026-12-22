//! The session process's host: the live host with the session's own files kept in memory.
//!
//! Every file `session_paths` names for the session (the checkpoint, the journal, the advisor
//! cache and the CPU sample) lives in [`SessionFiles`], which the process keeps for
//! its life, so a session leaves none of them on disk and starts empty after a restart. Every other
//! path goes to the live host as it is, and a shared file's update goes to the live host's writer,
//! which holds the file lock: the trait's unlocked default is never used for it.
//!
//! When the runtime directory could not be made private, the overlay hides it: every path inside
//! it reads as missing, a write there is dropped, and a shared file's update there fails, so the
//! render draws without the shared file and writes nothing into a directory others can touch.

use std::collections::HashMap;
use std::sync::Arc;

use gamebar_core::dirs::session_paths;
use gamebar_core::host::{DirEntry, FileStat, FsError, Host, SharedUpdate, update_now};
use gamebar_core::paths::Paths;
use serde_json::Value;

use crate::host::LiveHost;

/// One file kept in memory.
#[derive(Clone, Debug)]
struct MemFile {
    bytes: Vec<u8>,
    mtime_ms: f64,
}

/// The session's own files, kept in memory for the life of the process.
#[derive(Default)]
pub struct SessionFiles {
    files: HashMap<String, MemFile>,
}

impl SessionFiles {
    pub fn new() -> SessionFiles {
        SessionFiles::default()
    }

    /// Appends `bytes` to the file at `path`, creating it.
    pub fn append(&mut self, path: &str, bytes: &[u8]) {
        let f = self.files.entry(spelling(path)).or_insert(MemFile {
            bytes: Vec::new(),
            mtime_ms: 0.0,
        });
        f.bytes.extend_from_slice(bytes);
        f.mtime_ms = crate::assets::now_ms() as f64;
    }
}

/// One spelling per path, as the file system tells paths apart: separators unified, and case
/// folded on Windows.
fn spelling(path: &str) -> String {
    if cfg!(windows) {
        path.replace('\\', "/").to_lowercase()
    } else {
        path.to_owned()
    }
}

/// Whether `path` is `dir` or inside it, both already spelled by [`spelling`].
fn within(path: &str, dir: &str) -> bool {
    let dir = dir.trim_end_matches('/');
    path == dir
        || path
            .strip_prefix(dir)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// The live host of one render, with the session's files in memory.
pub struct Overlay<'h, 's> {
    inner: &'h mut LiveHost<'s>,
    files: &'h mut SessionFiles,
    /// The session's own paths, spelled by [`spelling`].
    own: Vec<String>,
    /// The runtime directory, spelled by [`spelling`], when it is hidden.
    hidden: Option<String>,
}

impl<'h, 's> Overlay<'h, 's> {
    /// The host for the session `session_id` over `inner`, its files in `files`; with
    /// `hidden_dir`, that directory is hidden (see the module's doc).
    pub fn new(
        inner: &'h mut LiveHost<'s>,
        files: &'h mut SessionFiles,
        session_id: &str,
        hidden_dir: Option<&str>,
    ) -> Overlay<'h, 's> {
        let p = session_paths(inner, session_id);
        let own_paths = [p.checkpoint, p.journal, p.adv, p.cpu];
        let own = own_paths.iter().map(|f| key_of(inner, f)).collect();
        let hidden = hidden_dir.map(|d| key_of(inner, d));
        Overlay {
            inner,
            files,
            own,
            hidden,
        }
    }

    /// The key of `path` when it is one of the session's own files.
    fn own_key(&self, path: &str) -> Option<String> {
        let key = key_of(self.inner, path);
        self.own.contains(&key).then_some(key)
    }

    fn is_hidden(&self, path: &str) -> bool {
        self.hidden
            .as_deref()
            .is_some_and(|dir| within(&key_of(self.inner, path), dir))
    }
}

/// The one spelling of `path` the overlay compares: `.`, `..` and doubled separators resolved,
/// then spelled by [`spelling`], so no way of writing a path slips past a check.
fn key_of(host: &LiveHost<'_>, path: &str) -> String {
    spelling(&host.paths().normalize(path))
}

/// The error of a shared file's update in a hidden directory.
fn hidden_error() -> FsError {
    FsError::Other("the runtime directory is not a private directory of this user".to_owned())
}

impl Host for Overlay<'_, '_> {
    fn paths(&self) -> &Paths {
        self.inner.paths()
    }

    fn utc_offset(&self) -> i64 {
        self.inner.utc_offset()
    }

    fn env(&self, key: &str) -> Option<String> {
        self.inner.env(key)
    }

    fn default_runtime_dir(&mut self) -> String {
        self.inner.default_runtime_dir()
    }

    fn home_dir(&self) -> String {
        self.inner.home_dir()
    }

    fn replayed(&mut self, name: &str) -> Option<Result<Value, String>> {
        self.inner.replayed(name)
    }

    fn live(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        self.inner.live(name, args)
    }

    fn read(&mut self, path: &str) -> Result<Vec<u8>, FsError> {
        if let Some(key) = self.own_key(path) {
            return self
                .files
                .files
                .get(&key)
                .map(|f| f.bytes.clone())
                .ok_or(FsError::NotFound);
        }
        if self.is_hidden(path) {
            return Err(FsError::NotFound);
        }
        self.inner.read(path)
    }

    fn read_tail(&mut self, path: &str, most: usize) -> Result<Vec<u8>, FsError> {
        if self.own_key(path).is_none() && !self.is_hidden(path) {
            return self.inner.read_tail(path, most);
        }
        let mut bytes = self.read(path)?;
        bytes.drain(..bytes.len().saturating_sub(most));
        Ok(bytes)
    }

    fn write(&mut self, path: &str, bytes: &[u8]) -> Result<(), FsError> {
        if let Some(key) = self.own_key(path) {
            let file = MemFile {
                bytes: bytes.to_vec(),
                mtime_ms: crate::assets::now_ms() as f64,
            };
            self.files.files.insert(key, file);
            return Ok(());
        }
        if self.is_hidden(path) {
            return Ok(());
        }
        self.inner.write(path, bytes)
    }

    fn remove(&mut self, path: &str) -> Result<(), FsError> {
        if let Some(key) = self.own_key(path) {
            return match self.files.files.remove(&key) {
                Some(_) => Ok(()),
                None => Err(FsError::NotFound),
            };
        }
        if self.is_hidden(path) {
            return Err(FsError::NotFound);
        }
        self.inner.remove(path)
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), FsError> {
        if self.own_key(from).is_some() || self.own_key(to).is_some() {
            let bytes = self.read(from)?;
            self.write(to, &bytes)?;
            return self.remove(from);
        }
        if self.is_hidden(from) || self.is_hidden(to) {
            return Err(FsError::NotFound);
        }
        self.inner.rename(from, to)
    }

    fn stat(&mut self, path: &str) -> Result<FileStat, FsError> {
        if let Some(key) = self.own_key(path) {
            return self
                .files
                .files
                .get(&key)
                .map(|f| FileStat {
                    is_dir: false,
                    size: f.bytes.len() as u64,
                    mtime_ms: f.mtime_ms,
                })
                .ok_or(FsError::NotFound);
        }
        if self.is_hidden(path) {
            return Err(FsError::NotFound);
        }
        self.inner.stat(path)
    }

    fn read_dir(&mut self, path: &str) -> Result<Vec<DirEntry>, FsError> {
        if self.is_hidden(path) {
            return Err(FsError::NotFound);
        }
        self.inner.read_dir(path)
    }

    fn mkdir_all(&mut self, path: &str) -> Result<(), FsError> {
        if self.is_hidden(path) {
            return Ok(());
        }
        self.inner.mkdir_all(path)
    }

    fn read_shared(&mut self, path: &str) -> Result<Vec<u8>, FsError> {
        if self.own_key(path).is_some() || self.is_hidden(path) {
            return self.read(path);
        }
        self.inner.read_shared(path)
    }

    fn update_shared(&mut self, path: &str, update: Arc<dyn SharedUpdate>) -> Result<(), FsError> {
        if self.own_key(path).is_some() {
            return update_now(self, path, update.as_ref());
        }
        if self.is_hidden(path) {
            return Err(hidden_error());
        }
        self.inner.update_shared(path, update)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::time::Duration;

    use gamebar_core::host::Updated;

    use crate::lock::FileLock;
    use crate::rates_writer::RatesWriter;

    /// A live host whose runtime directory is `rt`.
    fn live(rt: &Path) -> LiveHost<'static> {
        let env = [(
            "GAMEBAR_RUNTIME_DIR".to_owned(),
            rt.to_string_lossy().into_owned(),
        )]
        .into();
        LiveHost::new(Arc::new(HashMap::new()), env)
    }

    fn s(p: &Path) -> String {
        p.to_string_lossy().into_owned()
    }

    #[test]
    fn the_sessions_own_files_stay_in_memory_for_the_life_of_the_process() {
        let tmp = tempfile::tempdir().unwrap();
        let mut host = live(tmp.path());
        let mut files = SessionFiles::new();
        let sid = "abc";
        let checkpoint = tmp.path().join("gamebar_abc.json");
        let shared = tmp.path().join("shared.json");
        {
            let mut o = Overlay::new(&mut host, &mut files, sid, None);
            o.write(&s(&checkpoint), b"{\"offset\":0}").unwrap();
            o.write(&s(&shared), b"on disk").unwrap();
            assert_eq!(o.read(&s(&checkpoint)).unwrap(), b"{\"offset\":0}");
            assert_eq!(o.stat(&s(&checkpoint)).unwrap().size, 12);
        }
        assert!(
            !checkpoint.exists(),
            "a session's file never reaches the disk"
        );
        assert_eq!(std::fs::read(&shared).unwrap(), b"on disk");
        // The next render reads what the last one wrote.
        let mut o = Overlay::new(&mut host, &mut files, sid, None);
        assert_eq!(o.read(&s(&checkpoint)).unwrap(), b"{\"offset\":0}");
        let journal = format!("{}.jsonl", s(&checkpoint));
        assert_eq!(o.read(&journal), Err(FsError::NotFound));
    }

    #[test]
    fn a_hidden_directory_spelled_with_dots_still_hides_what_is_inside() {
        let tmp = tempfile::tempdir().unwrap();
        let rt = tmp.path().join("rt");
        std::fs::create_dir(&rt).unwrap();
        let planted = rt.join("rates.json");
        std::fs::write(&planted, "planted").unwrap();
        let mut host = live(&rt);
        let mut files = SessionFiles::new();
        let sep = std::path::MAIN_SEPARATOR;
        for spelled in [
            format!("{}{sep}.", s(&rt)),
            format!("{}{sep}x{sep}..", s(&rt)),
            format!("{}{sep}{sep}", s(&rt)),
        ] {
            let mut o = Overlay::new(&mut host, &mut files, "abc", Some(&spelled));
            assert_eq!(o.read(&s(&planted)), Err(FsError::NotFound), "{spelled}");
            let dotted = format!("{}{sep}.{sep}rates.json", s(&rt));
            assert_eq!(o.read(&dotted), Err(FsError::NotFound), "{spelled}");
        }
    }

    #[test]
    fn an_appended_journal_reads_back_whole() {
        let tmp = tempfile::tempdir().unwrap();
        let mut host = live(tmp.path());
        let mut files = SessionFiles::new();
        let journal = s(&tmp.path().join("gamebar_abc.json.jsonl"));
        files.append(&journal, b"a\n");
        files.append(&journal, b"b\n");
        let mut o = Overlay::new(&mut host, &mut files, "abc", None);
        assert_eq!(o.read(&journal).unwrap(), b"a\nb\n");
        assert_eq!(o.stat(&journal).unwrap().size, 4);
    }

    #[cfg(windows)]
    #[test]
    fn a_path_spelled_another_way_is_the_same_file() {
        let tmp = tempfile::tempdir().unwrap();
        let mut host = live(tmp.path());
        let mut files = SessionFiles::new();
        let mut o = Overlay::new(&mut host, &mut files, "abc", None);
        let checkpoint = s(&tmp.path().join("gamebar_abc.json"));
        let other = checkpoint.to_uppercase().replace('\\', "/");
        o.write(&other, b"x").unwrap();
        assert_eq!(o.read(&checkpoint).unwrap(), b"x");
        assert!(!Path::new(&checkpoint).exists());
    }

    /// Writes `new` whatever the file holds.
    struct New;

    impl SharedUpdate for New {
        fn apply(&self, _current: Option<&[u8]>, _may_replace: bool) -> Updated {
            Updated::Write(b"new".to_vec())
        }
    }

    #[test]
    fn a_shared_update_goes_to_the_live_hosts_writer() {
        let tmp = tempfile::tempdir().unwrap();
        let writer = RatesWriter::new();
        let mut host = live(tmp.path()).with_rates(&writer);
        let mut files = SessionFiles::new();
        let shared = tmp.path().join("rates.json");
        let lock = format!("{}.lock", s(&shared));
        let held = FileLock::acquire(Path::new(&lock), Duration::ZERO).unwrap();
        let mut o = Overlay::new(&mut host, &mut files, "abc", None);
        o.update_shared(&s(&shared), Arc::new(New)).unwrap();
        assert_eq!(o.read_shared(&s(&shared)).unwrap(), b"new");
        assert!(!shared.exists(), "written without the lock");
        drop(held);
        drop(writer);
        assert_eq!(std::fs::read(&shared).unwrap(), b"new");
    }

    #[test]
    fn a_hidden_runtime_directory_is_neither_read_nor_written() {
        let tmp = tempfile::tempdir().unwrap();
        let rt = tmp.path().join("rt");
        std::fs::create_dir(&rt).unwrap();
        let planted = rt.join("rates.json");
        std::fs::write(&planted, "planted").unwrap();
        let outside = tmp.path().join("outside.json");
        let mut host = live(&rt);
        let mut files = SessionFiles::new();
        let mut o = Overlay::new(&mut host, &mut files, "abc", Some(&s(&rt)));
        assert_eq!(o.read(&s(&planted)), Err(FsError::NotFound));
        assert!(o.write(&s(&rt.join("new.json")), b"x").is_ok());
        assert!(!rt.join("new.json").exists());
        assert!(o.update_shared(&s(&planted), Arc::new(New)).is_err());
        assert_eq!(o.read_shared(&s(&planted)), Err(FsError::NotFound));
        assert_eq!(std::fs::read(&planted).unwrap(), b"planted");
        o.write(&s(&outside), b"y").unwrap();
        assert_eq!(std::fs::read(&outside).unwrap(), b"y");
        // A sibling whose name starts like the hidden directory is not inside it.
        let sibling = tmp.path().join("rt2").join("x.json");
        std::fs::create_dir(tmp.path().join("rt2")).unwrap();
        o.write(&s(&sibling), b"z").unwrap();
        assert_eq!(o.read(&s(&sibling)).unwrap(), b"z");
        // The session's own files still work, in memory.
        let checkpoint = s(&rt.join("gamebar_abc.json"));
        o.write(&checkpoint, b"c").unwrap();
        assert_eq!(o.read(&checkpoint).unwrap(), b"c");
    }
}
