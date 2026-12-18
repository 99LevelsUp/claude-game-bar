//! Recorded cases: what a 3.x render read from outside and what it drew, and a [`Host`] that
//! plays such a case back.
//!
//! A case is a directory written by the 3.x recorder: `case.json` (the clock, environment,
//! payload and every outside read in the order made), `state/before/<root>/<path>` and
//! `state/after/<root>/<path>` (the bar's own state files around the render) and `output.txt`
//! (the lines drawn). Paths of the bar's own directories are written with a root token
//! (`{runtime}`, `{user}`, `{package}`) and expanded again here. The replay host keeps every file
//! in memory: a replay never touches the live runtime directory, user directory or settings.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::host::{DirEntry, FileStat, FsError, Host};
use crate::js::{Obj, Value, json_parse, json_stringify};
use crate::path::{Paths, Platform};

/// A case as read from its directory.
#[derive(Clone, Debug)]
pub struct Case {
    /// `case.json`, decoded.
    pub record: Value,
    /// `output.txt`
    pub output: Option<Vec<u8>>,
    /// State files before the render, by alias (`runtime/<path>`, `user/<path>`).
    pub before: BTreeMap<String, Vec<u8>>,
    /// State files after the render, by alias.
    pub after: BTreeMap<String, Vec<u8>>,
}

/// `decode` of the 3.x recorder: JSON in which `{"$number": "Infinity"}` and
/// `{"$undefined": true}` stand for the values plain JSON cannot hold.
pub fn decode(text: &str) -> Result<Value, String> {
    Ok(revive(json_parse(text)?))
}

fn revive(v: Value) -> Value {
    match v {
        Value::Arr(a) => Value::Arr(a.into_iter().map(revive).collect()),
        Value::Obj(o) => {
            let keys = o.keys();
            if keys.len() == 1 {
                match keys[0].as_str() {
                    "$number" => {
                        let s = o.at("$number").to_js_string();
                        return Value::Num(match s.as_str() {
                            "Infinity" => f64::INFINITY,
                            "-Infinity" => f64::NEG_INFINITY,
                            "NaN" => f64::NAN,
                            other => crate::js::string_to_number(other),
                        });
                    }
                    "$undefined" => return Value::Undefined,
                    _ => {}
                }
            }
            Value::Obj(
                o.entries()
                    .into_iter()
                    .map(|(k, v)| (k.clone(), revive(v.clone())))
                    .collect(),
            )
        }
        other => other,
    }
}

/// `encode` of the 3.x recorder: JSON that keeps Infinity, NaN and undefined.
pub fn encode(v: &Value) -> String {
    json_stringify(&bury(v), "").unwrap_or_default()
}

fn bury(v: &Value) -> Value {
    match v {
        Value::Undefined => crate::obj! { "$undefined" => true },
        Value::Num(n) if !n.is_finite() => {
            crate::obj! { "$number" => crate::js::num_to_string(*n) }
        }
        Value::Arr(a) => Value::Arr(a.iter().map(bury).collect()),
        Value::Obj(o) => Value::Obj(
            o.entries()
                .into_iter()
                .map(|(k, v)| (k.clone(), bury(v)))
                .collect(),
        ),
        other => other.clone(),
    }
}

impl Case {
    /// Reads a case through `read`, which returns the bytes of a file of the case directory by
    /// its path relative to the directory (forward slashes), or None when it is missing.
    pub fn load(read: impl Fn(&str) -> Option<Vec<u8>>) -> Result<Case, String> {
        let text = read("case.json").ok_or("case.json is missing")?;
        let record = decode(&String::from_utf8_lossy(&text))?;
        let mut before = BTreeMap::new();
        let mut after = BTreeMap::new();
        if let Some(files) = record.get("files").as_obj() {
            for (alias, f) in files.entries() {
                if f.get("before").truthy() {
                    before.insert(
                        alias.clone(),
                        read(&format!("state/before/{alias}")).unwrap_or_default(),
                    );
                }
                if f.get("after").truthy() {
                    after.insert(
                        alias.clone(),
                        read(&format!("state/after/{alias}")).unwrap_or_default(),
                    );
                }
            }
        }
        Ok(Case {
            output: read("output.txt"),
            record,
            before,
            after,
        })
    }

    pub fn platform(&self) -> Platform {
        Platform::from_name(self.record.get("platform").as_str().unwrap_or("linux"))
    }

    /// The tags the recorder gave the case ("scripts", "conversations").
    pub fn tags(&self) -> Vec<String> {
        self.record
            .get("tags")
            .as_arr()
            .map(|a| {
                a.iter()
                    .filter_map(|t| t.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Does the state file `alias` hold the bar's directories as roots (the face cache)?
    fn named(&self, alias: &str) -> bool {
        self.record.get("files").get(alias).get("roots").truthy()
    }
}

/// The files of the bar's own package a replay reads in place (games, skins, images).
pub trait PackageFiles {
    /// A file by its path inside the package, with forward slashes.
    fn read(&self, rel: &str) -> Option<Vec<u8>>;
    /// A directory's entries, or None when it is not a directory.
    fn read_dir(&self, rel: &str) -> Option<Vec<DirEntry>>;
}

/// The roots a replay moves the bar's directories to: absolute paths that exist nowhere.
pub fn replay_roots(platform: Platform) -> [(&'static str, String); 3] {
    match platform {
        Platform::Win32 => [
            ("runtime", "C:\\gamebar-replay\\runtime".into()),
            ("user", "C:\\gamebar-replay\\user".into()),
            ("package", "C:\\gamebar-replay\\package".into()),
        ],
        Platform::Linux => [
            ("runtime", "/gamebar-replay/runtime".into()),
            ("user", "/gamebar-replay/user".into()),
            ("package", "/gamebar-replay/package".into()),
        ],
    }
}

/// The JSON form of a directory, as it appears inside a JSON file's bytes.
fn json_form(dir: &str) -> String {
    let q = json_stringify(&Value::str(dir), "").unwrap_or_default();
    q[1..q.len() - 1].to_string()
}

fn replace_all_bytes(buf: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    if from.is_empty() {
        return buf.to_vec();
    }
    let mut out = Vec::with_capacity(buf.len());
    let mut i = 0;
    while i < buf.len() {
        if buf[i..].starts_with(from) {
            out.extend_from_slice(to);
            i += from.len();
        } else {
            out.push(buf[i]);
            i += 1;
        }
    }
    out
}

/// The start of the shared rate file's name (`metrics::ratelimits::shared_rates_file_name`).
const SHARED_RATES_PREFIX: &str = "claude-game-bar-ratelimits-";

/// 4.0 keeps 3.x's two rate files, the pool and the rate-health accumulator, as two parts of one
/// shared file. A replay is compared with 3.x's recording by reading each 3.x file back from its
/// part; a file whose part the shared file lacks is read as it is.
struct RatesView {
    file: String,
    /// The shared file is the one `GAMEBAR_RATELIMITS` names, where 3.x kept its pool.
    set: bool,
    runtime: String,
    pool_name: String,
    health_name: String,
    pool: Option<Vec<u8>>,
    health: Option<Vec<u8>>,
}

impl RatesView {
    /// The bytes of the 3.x file `file` as the shared file holds it; None when `file` is not one
    /// of the two or its part is missing.
    fn part_for(&self, host: &CaseHost, file: &str) -> Option<Option<Vec<u8>>> {
        if self.set && host.key(file) == host.key(&self.file) {
            return Some(self.pool.clone());
        }
        if host.key(&host.paths.dirname(file)) != host.key(&self.runtime) {
            return None;
        }
        let name = host.paths.basename(file);
        if !self.set && name == self.pool_name {
            return self.pool.clone().map(Some);
        }
        if name == self.health_name {
            return self.health.clone().map(Some);
        }
        None
    }
}

/// A host that plays a case back.
pub struct CaseHost<'a> {
    paths: Paths,
    roots: Vec<(String, String)>,
    package: &'a dyn PackageFiles,
    utc_offset: i64,
    env: HashMap<String, String>,
    observed: HashMap<String, Vec<Value>>,
    at: HashMap<String, usize>,
    files: BTreeMap<String, Vec<u8>>,
    dirs: BTreeSet<String>,
    /// Everything that went differently from the recording, besides output and state bytes.
    pub diverged: Vec<String>,
}

impl<'a> CaseHost<'a> {
    pub fn new(case: &Case, package: &'a dyn PackageFiles) -> CaseHost<'a> {
        let platform = case.platform();
        let roots: Vec<(String, String)> = replay_roots(platform)
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
        let package_root = roots[2].1.clone();
        let paths = Paths::new(platform, package_root);
        let mut host = CaseHost {
            paths,
            roots,
            package,
            utc_offset: case.record.get("utcOffset").as_num().unwrap_or(0.0) as i64,
            env: HashMap::new(),
            observed: HashMap::new(),
            at: HashMap::new(),
            files: BTreeMap::new(),
            dirs: BTreeSet::new(),
            diverged: Vec::new(),
        };
        if let Some(env) = host.expand_value(case.record.get("env")).as_obj() {
            for (k, v) in env.entries() {
                if let Some(s) = v.as_str() {
                    host.env.insert(k.clone(), s.to_string());
                }
            }
        }
        let runtime = host.root("runtime");
        let user = host.root("user");
        host.env
            .insert("GAMEBAR_RUNTIME_DIR".into(), runtime.clone());
        host.env.insert("GAMEBAR_USER_DIR".into(), user.clone());
        host.dirs.insert(runtime);
        host.dirs.insert(user);
        if let Some(obs) = host.expand_value(case.record.get("observed")).as_obj() {
            for (k, v) in obs.entries() {
                host.observed
                    .insert(k.clone(), v.as_arr().cloned().unwrap_or_default());
            }
        }
        for (alias, bytes) in &case.before {
            let file = host.file_of(alias);
            let bytes = if case.named(alias) {
                host.expand_bytes(bytes)
            } else {
                bytes.clone()
            };
            host.add_parents(&file);
            host.files.insert(file, bytes);
        }
        host
    }

    fn root(&self, name: &str) -> String {
        self.roots
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    }

    /// The path of a case alias (`runtime/a/b.json`).
    pub fn file_of(&self, alias: &str) -> String {
        let mut parts = alias.split('/');
        let root = self.root(parts.next().unwrap_or(""));
        let rest: Vec<&str> = parts.collect();
        let mut all = vec![root.as_str()];
        all.extend(rest);
        self.paths.join(&all)
    }

    /// Every root token in the strings inside `v` replaced by its directory.
    pub fn expand_value(&self, v: &Value) -> Value {
        map_strings(v, &|s| {
            let mut t = s.to_string();
            for (name, dir) in &self.roots {
                t = t.replace(&format!("{{{name}}}"), dir);
            }
            t
        })
    }

    /// Every root directory in the strings inside `v` replaced by its token, longest first.
    pub fn alias_value(&self, v: &Value) -> Value {
        let mut roots = self.roots.clone();
        roots.sort_by_key(|(_, d)| std::cmp::Reverse(d.len()));
        map_strings(v, &|s| {
            let mut t = s.to_string();
            for (name, dir) in &roots {
                t = t.replace(dir.as_str(), &format!("{{{name}}}"));
            }
            t
        })
    }

    fn expand_bytes(&self, b: &[u8]) -> Vec<u8> {
        let mut out = b.to_vec();
        for (name, dir) in &self.sorted_roots() {
            out = replace_all_bytes(
                &out,
                format!("{{{name}}}").as_bytes(),
                json_form(dir).as_bytes(),
            );
        }
        out
    }

    fn alias_bytes(&self, b: &[u8]) -> Vec<u8> {
        let mut out = b.to_vec();
        for (name, dir) in &self.sorted_roots() {
            out = replace_all_bytes(
                &out,
                json_form(dir).as_bytes(),
                format!("{{{name}}}").as_bytes(),
            );
        }
        out
    }

    fn sorted_roots(&self) -> Vec<(String, String)> {
        let mut roots = self.roots.clone();
        roots.sort_by_key(|(_, d)| std::cmp::Reverse(d.len()));
        roots
    }

    fn add_parents(&mut self, file: &str) {
        let mut dir = self.paths.dirname(file);
        loop {
            if !self.dirs.insert(dir.clone()) {
                break;
            }
            let up = self.paths.dirname(&dir);
            if up == dir {
                break;
            }
            dir = up;
        }
    }

    /// Case-insensitive on Windows, as its file systems are.
    fn key(&self, path: &str) -> String {
        let p = self.paths.resolve(&[path]);
        if self.paths.platform == Platform::Win32 {
            p.to_lowercase()
        } else {
            p
        }
    }

    fn find_file(&self, path: &str) -> Option<&String> {
        let k = self.key(path);
        self.files.keys().find(|f| self.key(f) == k)
    }

    /// A path inside the package, with forward slashes, or None.
    fn package_rel(&self, path: &str) -> Option<String> {
        let root = self.root("package");
        let rel = self.paths.relative(&root, path);
        if rel.is_empty() {
            return Some(String::new());
        }
        if rel.starts_with("..") || self.paths.is_absolute(&rel) {
            return None;
        }
        Some(rel.replace('\\', "/"))
    }

    /// Is `path` inside the runtime or the user directory, where a replay may write?
    fn writable(&self, path: &str) -> bool {
        ["runtime", "user"].iter().any(|r| {
            let rel = self.paths.relative(&self.root(r), path);
            !rel.is_empty() && !rel.starts_with("..") && !self.paths.is_absolute(&rel)
        })
    }

    /// The state files' bytes after the render, by alias, for every file the case names. 3.x's
    /// two rate files are read back from the shared rate file that replaces them.
    pub fn after(&self, case: &Case) -> BTreeMap<String, Option<Vec<u8>>> {
        let mut out = BTreeMap::new();
        let rates = self.rates_view();
        if let Some(files) = case.record.get("files").as_obj() {
            for alias in files.keys() {
                let file = self.file_of(alias);
                if let Some(part) = rates.as_ref().and_then(|r| r.part_for(self, &file)) {
                    out.insert(alias.clone(), part);
                    continue;
                }
                let bytes = self
                    .find_file(&file)
                    .and_then(|f| self.files.get(f))
                    .map(|b| {
                        if case.named(alias) {
                            self.alias_bytes(b)
                        } else {
                            b.clone()
                        }
                    });
                out.insert(alias.clone(), bytes);
            }
        }
        out
    }

    /// The shared rate file the replay wrote, as 3.x's two files, or None when it wrote none.
    fn rates_view(&self) -> Option<RatesView> {
        let runtime = self.root("runtime");
        let (file, set, key) = match self.env.get("GAMEBAR_RATELIMITS") {
            Some(set) if !set.is_empty() => {
                // The account the render read, which names 3.x's rate-health file.
                let key = self
                    .observed
                    .get("account")
                    .and_then(|l| l.first())
                    .map(|e| e.get("value").clone())
                    .unwrap_or(Value::Null);
                let key = if key.truthy() {
                    key.to_js_string()
                } else {
                    "global".to_string()
                };
                (set.clone(), true, key)
            }
            _ => {
                let file = self.files.keys().find(|f| {
                    self.key(&self.paths.dirname(f)) == self.key(&runtime)
                        && self.paths.basename(f).starts_with(SHARED_RATES_PREFIX)
                })?;
                let name = self.paths.basename(file);
                let key = name
                    .strip_prefix(SHARED_RATES_PREFIX)?
                    .strip_suffix(".json")?
                    .to_string();
                (file.clone(), false, key)
            }
        };
        let bytes = self.files.get(self.find_file(&file)?)?;
        let doc = json_parse(&String::from_utf8_lossy(bytes)).ok()?;
        if !doc.as_obj()?.has("v") {
            return None; // still the pool 3.x wrote there
        }
        let part = |k: &str| match doc.get(k) {
            v @ Value::Obj(_) => json_stringify(v, "").map(String::into_bytes),
            _ => None,
        };
        Some(RatesView {
            file,
            set,
            runtime,
            pool_name: format!("gamebar_ratelimits_{key}.json"),
            health_name: format!("gamebar_ratehealth_{key}.json"),
            pool: part("pool"),
            health: part("health"),
        })
    }

    /// The recorded reads the render did not make.
    pub fn unread(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .observed
            .iter()
            .filter(|(n, l)| self.at.get(*n).copied().unwrap_or(0) < l.len())
            .map(|(n, l)| {
                format!(
                    "{n}: read {} times, recorded {}",
                    self.at.get(n).copied().unwrap_or(0),
                    l.len()
                )
            })
            .collect();
        out.sort();
        out
    }
}

/// Every string inside `v`, keys included, mapped through `f`.
pub fn map_strings(v: &Value, f: &dyn Fn(&str) -> String) -> Value {
    match v {
        Value::Str(s) => Value::Str(f(s)),
        Value::Arr(a) => Value::Arr(a.iter().map(|x| map_strings(x, f)).collect()),
        Value::Obj(o) => Value::Obj(
            o.entries()
                .into_iter()
                .map(|(k, x)| (f(k), map_strings(x, f)))
                .collect::<Obj>(),
        ),
        other => other.clone(),
    }
}

impl Host for CaseHost<'_> {
    fn paths(&self) -> &Paths {
        &self.paths
    }

    fn utc_offset(&self) -> i64 {
        self.utc_offset
    }

    fn env(&self, key: &str) -> Option<String> {
        self.env.get(key).cloned()
    }

    fn default_runtime_dir(&mut self) -> String {
        self.root("runtime")
    }

    fn home_dir(&self) -> String {
        self.root("user")
    }

    fn replayed(&mut self, name: &str) -> Option<Result<Value, String>> {
        let list = self.observed.get(name).cloned().unwrap_or_default();
        let i = self.at.get(name).copied().unwrap_or(0);
        self.at.insert(name.to_string(), i + 1);
        let Some(entry) = list.get(i) else {
            self.diverged.push(format!(
                "{name}: read {} times, recorded {}",
                i + 1,
                list.len()
            ));
            return Some(Err(format!("replay diverged at {name}")));
        };
        if let Some(o) = entry.as_obj()
            && o.has("throws")
        {
            return Some(Err(o.at("throws").to_js_string()));
        }
        Some(Ok(entry.get("value").clone()))
    }

    fn live(&mut self, name: &str, _args: &Value) -> Result<Value, String> {
        self.diverged
            .push(format!("{name}: a live read during a replay"));
        Err(format!("no live reads in a replay ({name})"))
    }

    fn read(&mut self, path: &str) -> Result<Vec<u8>, FsError> {
        if let Some(f) = self.find_file(path).cloned() {
            return Ok(self.files[&f].clone());
        }
        if let Some(rel) = self.package_rel(path) {
            return self.package.read(&rel).ok_or(FsError::NotFound);
        }
        Err(FsError::NotFound)
    }

    fn write(&mut self, path: &str, bytes: &[u8]) -> Result<(), FsError> {
        if !self.writable(path) {
            self.diverged
                .push("a write outside the runtime and user directories".to_string());
            return Err(FsError::Other(
                "EACCES: outside the replay's directories".into(),
            ));
        }
        let dir = self.paths.dirname(path);
        if !self.dirs.iter().any(|d| self.key(d) == self.key(&dir)) {
            return Err(FsError::NotFound);
        }
        let key = self
            .find_file(path)
            .cloned()
            .unwrap_or_else(|| path.to_string());
        self.files.insert(key, bytes.to_vec());
        Ok(())
    }

    fn remove(&mut self, path: &str) -> Result<(), FsError> {
        match self.find_file(path).cloned() {
            Some(f) => {
                self.files.remove(&f);
                Ok(())
            }
            None => Err(FsError::NotFound),
        }
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), FsError> {
        let bytes = self.read(from)?;
        self.remove(from)?;
        self.write(to, &bytes)
    }

    fn stat(&mut self, path: &str) -> Result<FileStat, FsError> {
        if let Some(f) = self.find_file(path) {
            return Ok(FileStat {
                is_dir: false,
                size: self.files[f].len() as u64,
                mtime_ms: 0.0,
            });
        }
        let k = self.key(path);
        if self.dirs.iter().any(|d| self.key(d) == k) {
            return Ok(FileStat {
                is_dir: true,
                size: 0,
                mtime_ms: 0.0,
            });
        }
        if let Some(rel) = self.package_rel(path) {
            if self.package.read_dir(&rel).is_some() {
                return Ok(FileStat {
                    is_dir: true,
                    size: 0,
                    mtime_ms: 0.0,
                });
            }
            if let Some(b) = self.package.read(&rel) {
                return Ok(FileStat {
                    is_dir: false,
                    size: b.len() as u64,
                    mtime_ms: 0.0,
                });
            }
        }
        Err(FsError::NotFound)
    }

    fn read_dir(&mut self, path: &str) -> Result<Vec<DirEntry>, FsError> {
        let k = self.key(path);
        if self.dirs.iter().any(|d| self.key(d) == k) {
            let mut names: BTreeMap<String, bool> = BTreeMap::new();
            for d in &self.dirs {
                if self.key(&self.paths.dirname(d)) == k && self.key(d) != k {
                    names.insert(self.paths.basename(d), true);
                }
            }
            for f in self.files.keys() {
                if self.key(&self.paths.dirname(f)) == k {
                    names.insert(self.paths.basename(f), false);
                }
            }
            return Ok(names
                .into_iter()
                .map(|(name, is_dir)| DirEntry { name, is_dir })
                .collect());
        }
        if let Some(rel) = self.package_rel(path) {
            return self.package.read_dir(&rel).ok_or(FsError::NotFound);
        }
        Err(FsError::NotFound)
    }

    fn mkdir_all(&mut self, path: &str) -> Result<(), FsError> {
        if !self.writable(path)
            && self.key(path) != self.key(&self.root("runtime"))
            && self.key(path) != self.key(&self.root("user"))
        {
            return Err(FsError::Other(
                "EACCES: outside the replay's directories".into(),
            ));
        }
        let p = self.paths.join(&[path, "x"]);
        self.add_parents(&p);
        Ok(())
    }
}

/// Compares a replay with its case: the differences, empty when it matches byte for byte.
pub fn compare(
    case: &Case,
    output: Option<&[u8]>,
    after: &BTreeMap<String, Option<Vec<u8>>>,
    diverged: &[String],
) -> Vec<String> {
    let mut diffs: Vec<String> = diverged.to_vec();
    match (case.output.as_deref(), output) {
        (Some(want), Some(got)) if want == got => {}
        (Some(want), Some(got)) => diffs.push(format!(
            "output.txt differs at byte {}",
            first_difference(want, got)
        )),
        _ => diffs.push("output.txt differs".into()),
    }
    for (alias, got) in after {
        let want = case.after.get(alias);
        match (want, got) {
            (None, None) => {}
            (Some(w), Some(g)) if w == g => {}
            (Some(w), Some(g)) => diffs.push(format!(
                "state after differs: {alias} at byte {}",
                first_difference(w, g)
            )),
            (Some(_), None) => diffs.push(format!("state after differs: {alias} (not written)")),
            (None, Some(_)) => {
                diffs.push(format!("state after differs: {alias} (should not exist)"))
            }
        }
    }
    diffs
}

/// The index of the first byte where `a` and `b` differ.
pub fn first_difference(a: &[u8], b: &[u8]) -> usize {
    a.iter()
        .zip(b)
        .position(|(x, y)| x != y)
        .unwrap_or(a.len().min(b.len()))
}
