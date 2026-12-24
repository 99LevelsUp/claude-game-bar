//! An in-memory [`Host`] for the raster tests: files with their modification times, an
//! environment, recorded reads served in order, and a wall clock.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use serde_json::{Value, json};

use crate::host::{DirEntry, FileStat, FsError, Host};
use crate::paths::{Paths, Platform};

pub struct MemHost {
    paths: Paths,
    env: HashMap<String, String>,
    /// path -> (bytes, mtime in ms)
    files: BTreeMap<String, (Vec<u8>, f64)>,
    dirs: BTreeSet<String>,
    replays: HashMap<String, VecDeque<Value>>,
    /// Every outside read asked for, by name, in order.
    pub observed: Vec<String>,
    /// What `live("clock.wall")` answers; None fails the read.
    pub clock: Option<f64>,
    /// The modification time a write gives a file.
    pub write_time: f64,
    /// How many writes were made.
    pub writes: usize,
}

impl MemHost {
    pub fn new() -> MemHost {
        MemHost::with_platform(Platform::Linux)
    }

    pub fn with_platform(platform: Platform) -> MemHost {
        let cwd = if platform == Platform::Win32 {
            "C:\\"
        } else {
            "/"
        };
        MemHost {
            paths: Paths::new(platform, cwd),
            env: HashMap::new(),
            files: BTreeMap::new(),
            dirs: BTreeSet::new(),
            replays: HashMap::new(),
            observed: Vec::new(),
            clock: None,
            write_time: 0.0,
            writes: 0,
        }
    }

    pub fn set_env(&mut self, k: &str, v: &str) {
        self.env.insert(k.into(), v.into());
    }

    fn add_dirs(&mut self, file: &str) {
        let mut dir = self.paths.dirname(file);
        loop {
            self.dirs.insert(dir.clone());
            let up = self.paths.dirname(&dir);
            if up == dir {
                break;
            }
            dir = up;
        }
    }

    /// Puts a file (and its directories) in place, modified at time 0.
    pub fn put(&mut self, path: &str, bytes: &[u8]) {
        self.put_at(path, bytes, 0.0);
    }

    pub fn put_at(&mut self, path: &str, bytes: &[u8], mtime: f64) {
        self.add_dirs(path);
        self.files.insert(path.into(), (bytes.to_vec(), mtime));
    }

    pub fn mkdir(&mut self, path: &str) {
        let p = self.paths.join(&[path, "x"]);
        self.add_dirs(&p);
    }

    pub fn get(&self, path: &str) -> Option<&Vec<u8>> {
        self.files.get(path).map(|f| &f.0)
    }

    pub fn file_names(&self) -> Vec<String> {
        self.files.keys().cloned().collect()
    }

    /// Serves `value` the next time `name` is read.
    pub fn replay(&mut self, name: &str, value: Value) {
        self.replays
            .entry(name.into())
            .or_default()
            .push_back(value);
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
        "/runtime".into()
    }

    fn home_dir(&self) -> String {
        "/home".into()
    }

    fn replayed(&mut self, name: &str) -> Option<Result<Value, String>> {
        self.observed.push(name.into());
        self.replays
            .get_mut(name)
            .and_then(|q| q.pop_front())
            .map(Ok)
    }

    fn live(&mut self, name: &str, _args: &Value) -> Result<Value, String> {
        match (name, self.clock) {
            ("clock.wall", Some(t)) => Ok(json!(t)),
            _ => Err(format!("no live read {name}")),
        }
    }

    fn read(&mut self, path: &str) -> Result<Vec<u8>, FsError> {
        match self.files.get(path) {
            Some(f) => Ok(f.0.clone()),
            None if self.dirs.contains(path) => Err(FsError::Other("EISDIR".into())),
            None => Err(FsError::NotFound),
        }
    }

    fn write(&mut self, path: &str, bytes: &[u8]) -> Result<(), FsError> {
        if !self.dirs.contains(&self.paths.dirname(path)) || self.dirs.contains(path) {
            return Err(FsError::NotFound);
        }
        self.writes += 1;
        self.files
            .insert(path.into(), (bytes.to_vec(), self.write_time));
        Ok(())
    }

    fn remove(&mut self, path: &str) -> Result<(), FsError> {
        self.files.remove(path).map(|_| ()).ok_or(FsError::NotFound)
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), FsError> {
        let f = self.files.remove(from).ok_or(FsError::NotFound)?;
        self.files.insert(to.into(), f);
        Ok(())
    }

    fn stat(&mut self, path: &str) -> Result<FileStat, FsError> {
        if let Some((b, t)) = self.files.get(path) {
            return Ok(FileStat {
                is_dir: false,
                size: b.len() as u64,
                mtime_ms: *t,
            });
        }
        if self.dirs.contains(path) {
            return Ok(FileStat {
                is_dir: true,
                size: 0,
                mtime_ms: 0.0,
            });
        }
        Err(FsError::NotFound)
    }

    fn read_dir(&mut self, path: &str) -> Result<Vec<DirEntry>, FsError> {
        if !self.dirs.contains(path) {
            return Err(FsError::NotFound);
        }
        let mut out = Vec::new();
        for d in &self.dirs {
            if d != path && self.paths.dirname(d) == path {
                out.push(DirEntry {
                    name: self.paths.basename(d),
                    is_dir: true,
                });
            }
        }
        for f in self.files.keys() {
            if self.paths.dirname(f) == path {
                out.push(DirEntry {
                    name: self.paths.basename(f),
                    is_dir: false,
                });
            }
        }
        Ok(out)
    }

    fn mkdir_all(&mut self, path: &str) -> Result<(), FsError> {
        self.mkdir(path);
        Ok(())
    }
}
