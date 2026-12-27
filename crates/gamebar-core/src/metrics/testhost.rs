//! An in-memory host for the metrics' unit tests: files in a map, a settable environment, canned
//! live readings and a wall clock. POSIX paths; nothing is replayed.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;

use serde_json::{Value, json};

use crate::host::{DirEntry, FileStat, FsError, Host, SharedUpdate, update_now};
use crate::paths::{Paths, Platform};

pub struct MemHost {
    paths: Paths,
    pub env: HashMap<String, String>,
    pub files: BTreeMap<String, (Vec<u8>, f64)>,
    /// Canned answers to `live(name)`, in order; when none is left `clock.wall` answers
    /// `clock_ms`, `sys.clock` 0 and anything else an error.
    pub live: HashMap<String, VecDeque<Value>>,
    pub clock_ms: f64,
    /// Bumped on every write, so each write gives the file a new modification time.
    tick: f64,
    /// How many writes were made, the test's own included.
    pub writes: usize,
    /// A file another process writes between a render's read and its update: written (path,
    /// text) as the next `update_shared` starts.
    pub before_update: Option<(String, String)>,
    /// A file that is there and cannot be read.
    pub unreadable: Option<String>,
    /// The outside reads made, by name, in order.
    pub observed: Vec<String>,
}

impl MemHost {
    pub fn new() -> MemHost {
        let mut env = HashMap::new();
        env.insert("GAMEBAR_RUNTIME_DIR".to_string(), "/rt".to_string());
        env.insert("GAMEBAR_USER_DIR".to_string(), "/user".to_string());
        MemHost {
            paths: Paths::new(Platform::Linux, "/work"),
            env,
            files: BTreeMap::new(),
            live: HashMap::new(),
            clock_ms: 1_793_500_000_000.0,
            tick: 1_000_000.0,
            writes: 0,
            before_update: None,
            unreadable: None,
            observed: Vec::new(),
        }
    }

    pub fn set_env(&mut self, k: &str, v: &str) {
        self.env.insert(k.to_string(), v.to_string());
    }

    pub fn unset_env(&mut self, k: &str) {
        self.env.remove(k);
    }

    /// Writes a file as a test sets it up.
    pub fn put(&mut self, path: &str, text: &str) {
        let _ = self.write(path, text.as_bytes());
    }

    /// Appends to a file.
    pub fn append(&mut self, path: &str, text: &str) {
        let mut bytes = self
            .files
            .get(path)
            .map(|f| f.0.clone())
            .unwrap_or_default();
        bytes.extend_from_slice(text.as_bytes());
        let _ = self.write(path, &bytes);
    }

    /// Sets a file's modification time (milliseconds since the epoch).
    pub fn touch(&mut self, path: &str, mtime_ms: f64) {
        if let Some(f) = self.files.get_mut(path) {
            f.1 = mtime_ms;
        }
    }

    pub fn text(&self, path: &str) -> Option<String> {
        self.files
            .get(path)
            .map(|f| String::from_utf8_lossy(&f.0).into_owned())
    }

    fn is_dir(&self, path: &str) -> bool {
        let prefix = format!("{}/", path.trim_end_matches('/'));
        self.files.keys().any(|f| f.starts_with(&prefix))
    }
}

impl Host for MemHost {
    fn paths(&self) -> &Paths {
        &self.paths
    }
    fn utc_offset(&self) -> i64 {
        0
    }
    fn env(&self, key: &str) -> Option<String> {
        self.env.get(key).cloned()
    }
    fn default_runtime_dir(&mut self) -> String {
        "/tmp/gamebar".into()
    }
    fn home_dir(&self) -> String {
        "/home/u".into()
    }
    fn replayed(&mut self, name: &str) -> Option<Result<Value, String>> {
        self.observed.push(name.to_string());
        None
    }
    fn live(&mut self, name: &str, _args: &Value) -> Result<Value, String> {
        if let Some(v) = self.live.get_mut(name).and_then(|q| q.pop_front()) {
            return Ok(v);
        }
        if name == "clock.wall" {
            return Ok(json!(self.clock_ms));
        }
        if name == "sys.clock" {
            return Ok(json!(0));
        }
        Err(format!("no canned reading for {name}"))
    }
    fn read(&mut self, path: &str) -> Result<Vec<u8>, FsError> {
        if self.unreadable.as_deref() == Some(path) {
            return Err(FsError::Other("no access".into()));
        }
        self.files
            .get(path)
            .map(|f| f.0.clone())
            .ok_or(FsError::NotFound)
    }
    fn write(&mut self, path: &str, bytes: &[u8]) -> Result<(), FsError> {
        self.tick += 1.0;
        self.writes += 1;
        self.files
            .insert(path.to_string(), (bytes.to_vec(), self.tick));
        Ok(())
    }
    fn remove(&mut self, path: &str) -> Result<(), FsError> {
        self.files.remove(path).map(|_| ()).ok_or(FsError::NotFound)
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), FsError> {
        let f = self.files.remove(from).ok_or(FsError::NotFound)?;
        self.files.insert(to.to_string(), f);
        Ok(())
    }
    fn stat(&mut self, path: &str) -> Result<FileStat, FsError> {
        if let Some(f) = self.files.get(path) {
            return Ok(FileStat {
                is_dir: false,
                size: f.0.len() as u64,
                mtime_ms: f.1,
            });
        }
        if self.is_dir(path) {
            return Ok(FileStat {
                is_dir: true,
                size: 0,
                mtime_ms: 0.0,
            });
        }
        Err(FsError::NotFound)
    }
    fn read_dir(&mut self, path: &str) -> Result<Vec<DirEntry>, FsError> {
        let prefix = format!("{}/", path.trim_end_matches('/'));
        let mut names: BTreeMap<String, bool> = BTreeMap::new();
        for f in self.files.keys() {
            if let Some(rest) = f.strip_prefix(&prefix) {
                match rest.split_once('/') {
                    Some((dir, _)) => names.insert(dir.to_string(), true),
                    None => names.insert(rest.to_string(), false),
                };
            }
        }
        if names.is_empty() && !self.is_dir(path) {
            return Err(FsError::NotFound);
        }
        Ok(names
            .into_iter()
            .map(|(name, is_dir)| DirEntry { name, is_dir })
            .collect())
    }
    fn mkdir_all(&mut self, _path: &str) -> Result<(), FsError> {
        Ok(())
    }
    fn update_shared(&mut self, path: &str, update: Arc<dyn SharedUpdate>) -> Result<(), FsError> {
        if let Some((file, text)) = self.before_update.take() {
            self.put(&file, &text);
        }
        update_now(self, path, update.as_ref())
    }
}
