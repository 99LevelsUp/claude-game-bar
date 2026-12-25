//! Sessions with running scripts whose variables meet in one file, on a clock that the test moves.

use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use gamebar::lock::FileLock;
use gamebar::vars_store::VarsStore;
use gamebar::vars_sync::VarsSync;
use gamebar_core::host::FsError;
use gamebar_core::lua::{Entry, Package, Script, StepClock, Vars};

struct Setter;

impl Package for Setter {
    fn read(&self, path: &str, _: usize) -> Result<Vec<u8>, FsError> {
        // The function sets a variable, removes it for -1, and says what it is.
        let source = "surfaces.under = function(key, value)
            if value then vars[key] = if value == -1 then nil else value end
            return vars[key]
        end";
        match path {
            "skin.luau" => Ok(source.into()),
            _ => Err(FsError::NotFound),
        }
    }
}

struct Session {
    script: Script,
    sync: VarsSync,
    woken: Receiver<()>,
}

impl Session {
    fn start(dir: &Path) -> Session {
        let (store, stored, warning) = VarsStore::open(dir.join("skin"));
        assert_eq!(warning, None);
        let vars = Vars {
            stored,
            ..Vars::default()
        };
        let (wake, woken) = channel();
        let wake = move || wake.send(()).unwrap_or_default();
        let sync = VarsSync::start(store, wake).unwrap();
        Session {
            script: Script::load(Rc::new(Setter), vars, Rc::new(StepClock::standing())).unwrap(),
            sync,
            woken,
        }
    }

    fn call(&self, key: &str, value: Option<f64>) -> Option<f64> {
        let function = self.script.surface("under").unwrap();
        let call = |_: &_| function.call((key, value));
        self.script.enter(Entry::Click, call).unwrap()
    }

    fn set(&self, key: &str, value: f64) {
        self.call(key, Some(value));
    }

    fn get(&self, key: &str) -> Option<f64> {
        self.call(key, None)
    }

    /// Does what is due at `now`, and waits for what comes of it.
    fn step(&mut self, now: f64) {
        assert_eq!(self.sync.step(&self.script, now), None);
        while self.sync.next_wake().is_none() {
            self.woken.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(self.sync.step(&self.script, now), None);
        }
    }
}

fn read(dir: &Path) -> String {
    let text = fs::read_to_string(dir.join("skin").join("vars.luau"));
    text.unwrap_or_default().replace(['\n', '\t'], "")
}

#[test]
fn a_change_is_in_the_other_sessions_within_two_seconds() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut a, mut b) = (Session::start(tmp.path()), Session::start(tmp.path()));
    a.step(0.0);
    b.step(0.9);
    a.set("x", 1.0);
    // Not before the second is over.
    a.step(0.5);
    assert_eq!(read(tmp.path()), "");
    a.step(1.0);
    assert_eq!(read(tmp.path()), "{x = 1,}");
    b.step(1.5);
    assert_eq!(b.get("x"), None);
    b.step(1.9);
    assert_eq!(b.get("x"), Some(1.0));
    b.set("x", -1.0);
    b.step(2.9);
    a.step(3.0);
    assert_eq!(a.get("x"), None);
}

#[test]
fn clicks_are_saved_at_once_and_a_busy_script_is_not() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = Session::start(tmp.path());
    let mut saves = Vec::new();
    for now in 0..60 {
        a.set("x", now as f64);
        let before = read(tmp.path());
        a.step(now as f64);
        if read(tmp.path()) != before {
            saves.push(now);
        }
    }
    let at_once = 0..10;
    let later = [10, 20, 30, 40, 50];
    assert_eq!(saves, at_once.chain(later).collect::<Vec<_>>());
    // What waits is not lost, and others' changes come in all the time.
    fs::write(
        tmp.path().join("skin").join("vars.luau"),
        "{ x = 50, y = 1 }",
    )
    .unwrap();
    a.step(60.0);
    assert_eq!((a.get("x"), a.get("y")), (Some(59.0), Some(1.0)));
    assert_eq!(read(tmp.path()), "{x = 59,y = 1,}");
}

#[test]
fn a_change_made_while_one_is_saved_comes_next() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = Session::start(tmp.path());
    a.set("x", 1.0);
    a.sync.step(&a.script, 0.0);
    a.woken.recv_timeout(Duration::from_secs(5)).unwrap();
    a.set("x", 2.0);
    a.step(0.1);
    assert_eq!(
        (read(tmp.path()).as_str(), a.get("x")),
        ("{x = 1,}", Some(2.0))
    );
    a.step(1.0);
    assert_eq!(read(tmp.path()), "{x = 2,}");
}

#[test]
fn a_held_lock_holds_up_no_step_and_costs_no_save() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fs::create_dir(dir.join("skin")).unwrap();
    let lock = FileLock::acquire(&dir.join("skin").join("vars.lock"), Duration::from_secs(2));
    let mut a = Session::start(dir);
    a.set("x", 1.0);
    // The thread waits for 50 ms. One of these steps may be slow for reasons of its own.
    let is_quick = |now: i32| {
        let start = Instant::now();
        a.sync.step(&a.script, now as f64);
        let took = start.elapsed();
        a.step(now as f64);
        took < Duration::from_millis(45)
    };
    assert!((0..12).map(is_quick).filter(|q| *q).count() > 6);
    assert_eq!(read(dir), "");
    drop(lock.unwrap());
    let mut now = 12.0;
    while read(dir) != "{x = 1,}" {
        // A save more would be there only at 30.
        assert!(now < 20.0);
        a.step(now);
        now += 1.0;
    }
}

#[test]
fn the_last_change_is_saved_at_the_end() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mut a = Session::start(dir);
    // The reserve is used up, and an exchange runs.
    for now in 0..10 {
        a.set("x", now as f64);
        a.step(now as f64);
    }
    a.set("x", 10.0);
    a.sync.step(&a.script, 9.5);
    a.sync.step(&a.script, 10.0);
    a.set("x", 11.0);
    assert_eq!(a.sync.finish(&a.script, 10.0), None);
    assert_eq!(read(dir), "{x = 11,}");

    // Another script goes on here.
    a.script = Script::load(
        Rc::new(Setter),
        a.script.vars(),
        Rc::new(StepClock::standing()),
    )
    .unwrap();
    assert_eq!(a.get("x"), Some(11.0));
    a.set("x", 12.0);
    a.step(200.0);
    assert_eq!(read(dir), "{x = 12,}");

    // A file that is gone does not keep the end from saving.
    fs::remove_file(dir.join("skin").join("vars.luau")).unwrap();
    a.set("new", 1.0);
    a.sync.finish(&a.script, 201.0);
    assert_eq!(read(dir), "{new = 1,}");
}

#[test]
fn the_end_waits_only_so_long() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fs::create_dir(dir.join("skin")).unwrap();
    let _lock = FileLock::acquire(&dir.join("skin").join("vars.lock"), Duration::from_secs(2));
    let mut a = Session::start(dir);
    a.set("x", 1.0);
    let start = Instant::now();
    a.sync.finish(&a.script, 0.0);
    let took = start.elapsed();
    assert!(
        took >= Duration::from_millis(200) && took < Duration::from_secs(2),
        "{took:?}"
    );
    assert_eq!(read(dir), "");
    // The change is still one for the script that comes next.
    assert_eq!(a.script.vars().changes.len(), 1);
}
