//! What the integration tests share: a host over memory that reads the repository's own files
//! (games, fixtures, assets) from disk, the recorded metric sample, drawing helpers and a
//! clock for the script runner.
#![allow(dead_code)]

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gamebar_core::host::{DirEntry, FileStat, FsError, Host};
use gamebar_core::js::{Obj, Value, json_parse};
use gamebar_core::layout::draw::draw_fit;
use gamebar_core::layout::fit::{Fit, Placed, fit_tree};
use gamebar_core::nodes::{AssetResolver, FitEnv, RenderCtx};
use gamebar_core::path::{Paths, Platform};
use gamebar_core::script::batch::ScriptRunner;
use gamebar_core::script::{Entry, Outcome, SkinScript};
use gamebar_core::skin::load::{SkinFile, build_skin_file};
use gamebar_core::skin::resolve::{Report, resolve_tree};
use gamebar_core::skin::toml_doc::parse_toml;
use gamebar_core::skin::vars::Scope;

/// The repository root: the package root the games are read from.
pub fn repo_root() -> String {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..");
    let p = std::fs::canonicalize(p).expect("the repository root");
    let s = p.to_string_lossy().to_string();
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
}

/// Where a file of the checkout is on disk. The skins still name the mugshot's images inside
/// `packages/`, but the images are a test fixture, so only the tests draw them.
pub fn on_disk(path: &Path) -> PathBuf {
    let slashed = path.to_string_lossy().replace('\\', "/");
    match slashed.split_once("packages/doom/images/mugshot") {
        Some((_, rest)) => Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/mugshot")
            .join(rest.trim_start_matches('/')),
        None => path.to_path_buf(),
    }
}

/// A host over memory. Paths under the repository root are read from disk (never written);
/// everything else lives in memory.
pub struct TestHost {
    pub paths: Paths,
    pub env: HashMap<String, String>,
    pub files: BTreeMap<String, (Vec<u8>, f64)>,
    pub dirs: BTreeSet<String>,
    pub home: String,
    pub mem: String,
    pub observed: Vec<String>,
    clock: f64,
}

impl TestHost {
    pub fn new() -> TestHost {
        let platform = Platform::host();
        let root = repo_root();
        let paths = Paths::new(platform, root);
        let mem = if platform == Platform::Win32 {
            "C:\\gamebar-test".to_string()
        } else {
            "/gamebar-test".to_string()
        };
        let home = paths.join(&[&mem, "home"]);
        let mut h = TestHost {
            env: HashMap::new(),
            files: BTreeMap::new(),
            dirs: BTreeSet::new(),
            home,
            observed: Vec::new(),
            clock: 1_000.0,
            mem: mem.clone(),
            paths,
        };
        let user = h.at(&["user"]);
        h.set_env("GAMEBAR_USER_DIR", &user);
        h.dirs.insert(mem);
        h
    }

    /// A path in memory.
    pub fn at(&self, parts: &[&str]) -> String {
        let mut all = vec![self.mem.as_str()];
        all.extend(parts);
        self.paths.join(&all)
    }

    pub fn set_env(&mut self, k: &str, v: &str) {
        self.env.insert(k.into(), v.into());
    }

    pub fn put(&mut self, file: &str, text: &str) {
        let _ = Host::write(self, file, text.as_bytes());
    }

    pub fn get(&mut self, file: &str) -> Option<String> {
        Host::read_text(self, file).ok()
    }

    fn key(&self, p: &str) -> String {
        let r = self.paths.resolve(&[p]);
        if self.paths.platform == Platform::Win32 {
            r.to_lowercase()
        } else {
            r
        }
    }

    fn on_disk(&self, p: &str) -> bool {
        let k = self.key(p);
        let root = self.key(&self.paths.cwd);
        k == root || k.starts_with(&format!("{root}{}", self.paths.sep()))
    }

    fn add_parents(&mut self, file: &str) {
        let mut d = self.paths.dirname(file);
        loop {
            let k = self.key(&d);
            if !self.dirs.insert(k) {
                break;
            }
            let up = self.paths.dirname(&d);
            if up == d {
                break;
            }
            d = up;
        }
    }
}

impl Host for TestHost {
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
        self.at(&["runtime"])
    }
    fn home_dir(&self) -> String {
        self.home.clone()
    }
    fn replayed(&mut self, name: &str) -> Option<Result<Value, String>> {
        self.observed.push(name.to_string());
        None
    }
    fn live(&mut self, name: &str, _args: &Value) -> Result<Value, String> {
        Err(format!("no live read {name} in a test"))
    }
    fn read(&mut self, path: &str) -> Result<Vec<u8>, FsError> {
        if let Some((b, _)) = self.files.get(&self.key(path)) {
            return Ok(b.clone());
        }
        if self.on_disk(path) {
            return std::fs::read(on_disk(Path::new(path))).map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => FsError::NotFound,
                _ => FsError::Other(e.to_string()),
            });
        }
        Err(FsError::NotFound)
    }
    fn write(&mut self, path: &str, bytes: &[u8]) -> Result<(), FsError> {
        if self.on_disk(path) {
            return Err(FsError::Other(
                "EACCES: the repository is read-only in tests".into(),
            ));
        }
        self.clock += 1.0;
        let k = self.key(path);
        self.files.insert(k, (bytes.to_vec(), self.clock));
        self.add_parents(path);
        Ok(())
    }
    fn remove(&mut self, path: &str) -> Result<(), FsError> {
        match self.files.remove(&self.key(path)) {
            Some(_) => Ok(()),
            None => Err(FsError::NotFound),
        }
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), FsError> {
        let v = self
            .files
            .remove(&self.key(from))
            .ok_or(FsError::NotFound)?;
        let k = self.key(to);
        self.files.insert(k, v);
        self.add_parents(to);
        Ok(())
    }
    fn stat(&mut self, path: &str) -> Result<FileStat, FsError> {
        let k = self.key(path);
        if let Some((b, t)) = self.files.get(&k) {
            return Ok(FileStat {
                is_dir: false,
                size: b.len() as u64,
                mtime_ms: *t,
            });
        }
        if self.dirs.contains(&k) {
            return Ok(FileStat {
                is_dir: true,
                size: 0,
                mtime_ms: 0.0,
            });
        }
        if self.on_disk(path) {
            let m = std::fs::metadata(on_disk(Path::new(path))).map_err(|_| FsError::NotFound)?;
            return Ok(FileStat {
                is_dir: m.is_dir(),
                size: m.len(),
                mtime_ms: 0.0,
            });
        }
        Err(FsError::NotFound)
    }
    fn read_dir(&mut self, path: &str) -> Result<Vec<DirEntry>, FsError> {
        let k = self.key(path);
        if self.on_disk(path) {
            let mut out = Vec::new();
            for e in std::fs::read_dir(on_disk(Path::new(path))).map_err(|_| FsError::NotFound)? {
                let e = e.map_err(|e| FsError::Other(e.to_string()))?;
                out.push(DirEntry {
                    name: e.file_name().to_string_lossy().to_string(),
                    is_dir: e.file_type().map(|t| t.is_dir()).unwrap_or(false),
                });
            }
            return Ok(out);
        }
        if !self.dirs.contains(&k) {
            return Err(FsError::NotFound);
        }
        let mut names: BTreeMap<String, bool> = BTreeMap::new();
        for d in &self.dirs {
            if self.key(&self.paths.dirname(d)) == k && *d != k {
                names.insert(self.paths.basename(d), true);
            }
        }
        for f in self.files.keys() {
            if self.key(&self.paths.dirname(f)) == k {
                names.insert(self.paths.basename(f), false);
            }
        }
        Ok(names
            .into_iter()
            .map(|(name, is_dir)| DirEntry { name, is_dir })
            .collect())
    }
    fn mkdir_all(&mut self, path: &str) -> Result<(), FsError> {
        let p = self.paths.join(&[path, "x"]);
        self.add_parents(&p);
        Ok(())
    }
}

/// A value as JSON, for comparing values in assertions (undefined reads "undefined").
pub fn j(v: &Value) -> String {
    gamebar_core::js::json_stringify(v, "").unwrap_or_else(|| "undefined".into())
}

/// Two values are equal as JSON (numbers, strings, arrays and objects by content).
#[macro_export]
macro_rules! eqv {
    ($a:expr, $b:expr $(, $($m:tt)*)?) => {
        assert_eq!($crate::common::j(&$a), $crate::common::j(&$b) $(, $($m)*)?)
    };
}

/// The recorded metric sample the skins are drawn with.
pub fn raw_sample() -> Obj {
    match json_parse(include_str!("raw_sample.json")).expect("the sample parses") {
        Value::Obj(o) => o,
        _ => unreachable!(),
    }
}

/// A JSON object.
pub fn obj(json: &str) -> Obj {
    match json_parse(json).expect("valid JSON") {
        Value::Obj(o) => o,
        v => panic!("not an object: {v:?}"),
    }
}

/// The stack the stack-limit tests run on: below the 2 MiB of a test thread, above what the
/// worst cases measured, so a change that eats the margin fails a test instead of waiting for a
/// skin to overflow a real stack.
///
/// The worst case, a tree MAX_DEPTH deep with the deepest variable value at its deepest node
/// (tests/load.rs), needed 1292 KiB in an unoptimised build and 457 KiB in a release build on
/// x86_64 Windows; the stack-limit tests of tests/expr.rs needed at most 1040 KiB and 394 KiB.
/// 1.75 MiB leaves that worst case about two fifths more than it uses, room for the larger frames
/// of other targets (CI runs the unoptimised tests on x86_64 and aarch64 Linux too, unmeasured
/// here) while still failing well before the 2 MiB a test thread has. The release figure guards
/// the 1 MiB of a Windows main thread with a quarter to spare; CI does not run release tests,
/// so it is checked only by `cargo test --release` by hand.
///
/// GAMEBAR_TEST_STACK (bytes) overrides it, to measure a case's smallest passing stack by
/// bisection: `GAMEBAR_TEST_STACK=1300000 cargo test --test load -- --exact <test>`.
#[cfg(debug_assertions)]
pub const GUARD_STACK: usize = 1792 << 10;
#[cfg(not(debug_assertions))]
pub const GUARD_STACK: usize = 768 << 10;

/// Runs `f` on a thread with GUARD_STACK of stack; a panic in `f` fails the caller.
pub fn on_guard_stack(f: impl FnOnce() + Send + 'static) {
    let size = std::env::var("GAMEBAR_TEST_STACK")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(GUARD_STACK);
    let run = std::thread::Builder::new()
        .stack_size(size)
        .spawn(f)
        .expect("a thread");
    if let Err(e) = run.join() {
        std::panic::resume_unwind(e);
    }
}

/// A line without its escapes.
pub fn strip(s: &str) -> String {
    gamebar_core::text::strip_ansi(s)
}

/// A skin file built from TOML (with `version = 2` in front), warnings and all.
pub fn build(host: &TestHost, toml: &str) -> SkinFile {
    let data = parse_toml(&format!("version = 2\n{toml}")).expect("valid TOML");
    build_skin_file(host, &data, Some("t.toml")).expect("builds")
}

/// A skin file that must load without a warning.
pub fn load(host: &TestHost, toml: &str) -> SkinFile {
    let f = build(host, toml);
    let msgs: Vec<&str> = f.warnings.iter().map(|w| w.message.as_str()).collect();
    assert!(msgs.is_empty(), "{}", msgs.join("\n"));
    f
}

/// The asset store of a checkout: a game's assets in `packages/<game>/`, a skin's own in its
/// folder.
pub struct Checkout {
    pub folder: Option<String>,
    pub reports: Vec<(String, String)>,
}

impl AssetResolver for Checkout {
    fn resolve(&mut self, host: &mut dyn Host, reference: &str) -> Option<String> {
        use gamebar_core::skin_assets::{AssetRef, parse_asset_ref};
        let (root, rel) = match parse_asset_ref(reference) {
            AssetRef::Game { game, path } => {
                let dir = host
                    .paths()
                    .join(&[&host.paths().cwd.clone(), "packages", &game]);
                (Some(dir), path)
            }
            AssetRef::Own { path } => (self.folder.clone(), path),
            AssetRef::Package { .. } => return None,
        };
        let root = root?;
        if rel.is_empty() || host.paths().is_absolute(&rel) {
            return None;
        }
        let file = host.paths().resolve(&[&root, &rel]);
        if host.exists(&file) {
            Some(file)
        } else {
            self.report("asset-not-found", reference);
            None
        }
    }
    fn report(&mut self, cause: &str, reference: &str) {
        self.reports.push((cause.into(), reference.into()));
    }
}

/// A drawing of one entry: the fit, the lines and their text.
pub struct Drawn {
    pub fit: Fit,
    pub lines: Vec<String>,
    pub text: Vec<String>,
    pub reports: Vec<Report>,
}

/// Options of a drawing.
pub struct Opts<'a> {
    pub width: f64,
    pub rows: f64,
    pub game: Option<&'a Obj>,
    pub skin_vars: Option<&'a Obj>,
    pub values: Obj,
    pub scripts: Obj,
    pub lines: Obj,
    pub tick: f64,
    pub now: f64,
    pub assets: bool,
}

impl Default for Opts<'_> {
    fn default() -> Self {
        Opts {
            width: 200.0,
            rows: 8.0,
            game: None,
            skin_vars: None,
            values: Obj::new(),
            scripts: Obj::new(),
            lines: Obj::new(),
            tick: 0.0,
            now: 0.0,
            assets: false,
        }
    }
}

/// An entry of a skin file resolved, fitted and drawn.
pub fn draw(host: &mut TestHost, f: &SkinFile, entry: &str, o: Opts) -> Drawn {
    try_draw(host, f, entry, o).expect("draws")
}

pub fn draw_root(host: &mut TestHost, root: &gamebar_core::skin::load::Node, o: Opts) -> Drawn {
    try_draw_root(host, root, o).expect("draws")
}

pub fn try_draw(host: &mut TestHost, f: &SkinFile, entry: &str, o: Opts) -> Result<Drawn, String> {
    let e = f.entry(entry).expect("the entry").clone();
    try_draw_root(host, &e.root, o)
}

pub fn try_draw_root(
    host: &mut TestHost,
    root: &gamebar_core::skin::load::Node,
    o: Opts,
) -> Result<Drawn, String> {
    let scope: Rc<Scope> = Scope::new(o.game, o.skin_vars, None, &o.values, o.now, o.tick);
    let mut reports = Vec::new();
    let tree = resolve_tree(root, &scope, &o.values, &mut |r| reports.push(r));
    let mut checkout = Checkout {
        folder: None,
        reports: Vec::new(),
    };
    let mut env = FitEnv {
        host,
        assets: if o.assets { Some(&mut checkout) } else { None },
        step: "octant".into(),
    };
    let fit = fit_tree(tree, o.width, o.rows, &mut env, &mut |r| reports.push(r));
    let mut checkout2 = Checkout {
        folder: None,
        reports: Vec::new(),
    };
    let mut ctx = RenderCtx {
        host,
        assets: if o.assets { Some(&mut checkout2) } else { None },
        tick: o.tick,
        step: "octant".into(),
        now: o.now,
        blank: false,
    };
    let lines = draw_fit(&fit, o.width, &o.values, &mut ctx, &o.scripts, &o.lines)?;
    let text = lines.iter().map(|l| strip(l)).collect();
    Ok(Drawn {
        fit,
        lines,
        text,
        reports,
    })
}

/// A bundled skin by name drawn with its game's vars and line sets, without assets (a sprite keeps
/// its place blank, so nothing is rasterised).
pub fn draw_named(
    host: &mut TestHost,
    reg: &gamebar_core::games::Registry,
    cache: &mut gamebar_core::skin::load::SkinCache,
    name: &str,
    o: Opts,
) -> Drawn {
    let skin = gamebar_core::select::find_skin(host, reg, name).expect("a bundled skin");
    let game = skin.game.clone().expect("a bundled game");
    let entry = gamebar_core::skin_assets::entry_of(host, cache, &skin).expect("an entry");
    let lines = game.lines.clone();
    draw_root(
        host,
        &entry.root,
        Opts {
            game: Some(&game.vars),
            skin_vars: entry.vars.as_ref(),
            lines,
            assets: false,
            ..o
        },
    )
}

/// Every placed node by element id (the last placement of an id wins, as the JavaScript's object
/// did).
pub fn ids(fit: &Fit) -> HashMap<String, Placed> {
    let mut out = HashMap::new();
    fn walk(fit: &Fit, p: &Placed, out: &mut HashMap<String, Placed>) {
        out.insert(fit.tree.nodes[p.r].id.clone(), p.clone());
        for k in &p.kids {
            walk(fit, k, out);
        }
    }
    if let Some(p) = &fit.placed {
        walk(fit, p, &mut out);
    }
    out
}

/// A clock for the script runner that moves only while a call runs, as time passes during a real
/// call: each call takes its input's `ms` (as a test script that busy-waits `input.ms` would),
/// else `cost`. Reading the clock never moves it, so how often the runner reads it cannot change a
/// result.
#[derive(Clone)]
pub struct CallClock {
    pub time: Rc<Cell<f64>>,
    pub cost: Rc<Cell<f64>>,
}

/// A loaded program whose calls take time on a [`CallClock`].
struct Timed {
    inner: Rc<dyn SkinScript>,
    clock: CallClock,
}

impl SkinScript for Timed {
    fn defines(&self, entry: Entry) -> bool {
        self.inner.defines(entry)
    }
    fn call(
        &self,
        entry: Entry,
        input: &Value,
        expired: &mut dyn FnMut() -> bool,
    ) -> Result<Outcome, String> {
        let ms = input.get("ms").as_num().unwrap_or(self.clock.cost.get());
        self.clock.time.set(self.clock.time.get() + ms);
        self.inner.call(entry, input, expired)
    }
}

impl CallClock {
    /// A clock at `start` ms whose calls take no time.
    pub fn new(start: f64) -> CallClock {
        CallClock {
            time: Rc::new(Cell::new(start)),
            cost: Rc::new(Cell::new(0.0)),
        }
    }

    /// A runner on this clock, its calls timed by it.
    pub fn runner(&self) -> ScriptRunner {
        let (read, timed) = (self.clone(), self.clone());
        ScriptRunner::new(move || read.time.get()).wrap_programs(move |inner| {
            Rc::new(Timed {
                inner,
                clock: timed.clone(),
            })
        })
    }
}

/// The cases `corpus/divergences.md` excuses, with their reasons: lines of the form
/// "- `case-name`: reason".
pub fn divergences(root: &std::path::Path) -> std::collections::BTreeMap<String, String> {
    let text = std::fs::read_to_string(root.join("corpus/divergences.md")).unwrap_or_default();
    text.lines()
        .filter_map(|l| {
            let rest = l.strip_prefix("- `")?;
            let (name, reason) = rest.split_once('`')?;
            Some((
                name.to_string(),
                reason.trim_start_matches(':').trim().to_string(),
            ))
        })
        .collect()
}
