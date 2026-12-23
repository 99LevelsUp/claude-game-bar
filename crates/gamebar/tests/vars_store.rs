//! The variables of a skin on disk, shared by several processes: each is a store of its own here.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gamebar::lock::FileLock;
use gamebar::vars_store::{Answer, VarsStore, delete};
use gamebar_core::lua::{
    Changes, Key, Literal, Stored, VARS_ENTRIES, VARS_LEVELS, VARS_SIZE, parse,
};

fn data(text: &str) -> Literal {
    parse(text.as_bytes(), 40, usize::MAX).unwrap()
}

fn written(vars: &Stored) -> String {
    Literal::Table(vars.clone()).write()
}

/// A process with its store, and what its script would know.
struct Session {
    store: VarsStore,
    base: Arc<Stored>,
    changes: Changes,
}

impl Session {
    fn open(dir: &Path) -> (Session, Option<String>) {
        let (store, base, warning) = VarsStore::open(dir.join("skin"));
        let changes = Changes::new();
        let session = Session {
            store,
            base,
            changes,
        };
        (session, warning)
    }

    fn start(dir: &Path) -> Session {
        let (session, warning) = Session::open(dir);
        assert_eq!(warning, None);
        session
    }

    fn change(&mut self, changes: &[(&str, &str)]) {
        for (key, value) in changes {
            let value = (*value != "nil").then(|| data(value));
            self.changes.insert(Key::from(*key), value);
        }
    }

    fn exchange(&mut self, may_write: bool) -> Answer {
        let answer = self.store.exchange(&self.base, &self.changes, may_write);
        // What the file has otherwise than before is settled, one way or the other.
        let (old, new) = (&self.base, &answer.file);
        self.changes.retain(|key, _| old.get(key) == new.get(key));
        self.base = answer.file.clone();
        answer
    }

    /// Changes variables and saves them. Returns the file as the session sees it then.
    fn save(&mut self, changes: &[(&str, &str)]) -> String {
        self.change(changes);
        let answer = self.exchange(true);
        assert_eq!(answer.warning, None);
        written(&answer.file)
    }

    fn look(&mut self) -> String {
        let answer = self.exchange(false);
        assert_eq!((answer.warning, answer.has_written), (None, false));
        written(&answer.file)
    }
}

fn file(dir: &Path) -> PathBuf {
    dir.join("skin").join("vars.luau")
}

fn read(dir: &Path) -> String {
    fs::read_to_string(file(dir)).unwrap()
}

/// Writes the file as an editor would.
fn edit_by_hand(dir: &Path, text: &str) {
    fs::create_dir_all(dir.join("skin")).unwrap();
    fs::write(file(dir), text).unwrap();
}

/// The variables that a new session finds.
fn found(dir: &Path) -> String {
    written(&Session::start(dir).base)
}

#[test]
fn changes_of_two_processes_come_together() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (mut a, mut b) = (Session::start(dir), Session::start(dir));
    // Nothing changed, nothing is made.
    assert_eq!(a.save(&[]), "{}");
    assert!(!dir.join("skin").exists());

    a.save(&[("x", "1"), ("both", "'a'")]);
    let all = "{both = \"a\", x = 1, y = {2, k = true}}";
    assert_eq!(b.save(&[("y", "{ 2, k = true }"), ("both", "'b'")]), all);
    assert_eq!(b.changes, Changes::new());
    assert_eq!(a.look(), all);
    assert_eq!(found(dir), all);
    // Who saw the file may change it, and remove what is in it.
    b.save(&[("both", "'b'"), ("x", "nil")]);
    assert_eq!(a.look(), "{both = \"b\", y = {2, k = true}}");
}

#[test]
fn the_file_is_one_table_that_its_user_may_edit() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mut a = Session::start(dir);
    a.save(&[("size", "7"), ("list", "{ 1, 2 }"), ("not a name", "true")]);
    assert_eq!(
        read(dir),
        "{\n\tlist = {1, 2},\n\t[\"not a name\"] = true,\n\tsize = 7,\n}\n"
    );
    let by_hand = "-- mine\n{ list = { 3 }, size = 7, new = 1 }";
    edit_by_hand(dir, by_hand);
    assert_eq!(a.look(), "{list = {3}, new = 1, size = 7}");
    // What changes nothing leaves even the comment.
    assert_eq!(a.save(&[("size", "7")]), "{list = {3}, new = 1, size = 7}");
    assert_eq!(read(dir), by_hand);
    a.save(&[("size", "8")]);
    assert_eq!(read(dir), "{\n\tlist = {3},\n\tnew = 1,\n\tsize = 8,\n}\n");
}

#[test]
fn a_look_writes_nothing_and_keeps_the_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (mut a, mut b) = (Session::start(dir), Session::start(dir));
    a.save(&[("x", "1")]);
    b.change(&[("y", "1")]);
    let answer = b.exchange(false);
    assert!(!answer.is_done && !answer.has_written);
    assert_eq!(written(&answer.file), "{x = 1}");
    assert_eq!(b.save(&[]), "{x = 1, y = 1}");
}

#[test]
fn the_largest_values_read_back() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mut a = Session::start(dir);
    let deep = "{".repeat(VARS_LEVELS) + &"}".repeat(VARS_LEVELS);
    assert_eq!(a.save(&[("deep", &deep)]), format!("{{deep = {deep}}}"));
    assert_eq!(found(dir), format!("{{deep = {deep}}}"));

    let list = |n: usize| format!("{{{}}}", "true,".repeat(n));
    a.save(&[("deep", "nil"), ("list", &list(VARS_ENTRIES - 1))]);
    assert_eq!(found(dir).matches("true").count(), VARS_ENTRIES - 1);
    let text = "x".repeat(VARS_SIZE - "{\n\ttext = \"\",\n}\n".len());
    a.save(&[("list", "nil"), ("text", &format!("'{text}'"))]);
    assert_eq!(read(dir).len(), VARS_SIZE);
    assert!(found(dir).contains(&text));
}

#[test]
fn a_change_waits_until_there_is_room_for_it() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (mut a, mut b) = (Session::start(dir), Session::start(dir));
    let list = |n| format!("{{{}}}", "1,".repeat(n));
    b.save(&[("y", &list(6000))]);
    a.change(&[("x", &list(5000)), ("n", "2")]);
    let full = a.exchange(true);
    assert!(full.is_done && full.warning.is_none());
    assert_eq!(full.merged.left_out.len(), 1);
    assert_eq!(a.changes.len(), 1);
    assert!(found(dir).starts_with("{n = 2, y = "));
    b.save(&[("y", "nil")]);
    a.save(&[]);
    assert_eq!(found(dir).matches('1').count(), 5000);
}

/// Texts that are no variables.
fn no_data() -> Vec<String> {
    vec![
        "{ x = os.exit() }".into(),
        "return { x = 1 }".into(),
        "{ x = 5, ".into(),
        "7".into(),
        String::new(),
        format!("{{ x = '{}' }}", "x".repeat(VARS_SIZE)),
        // Each of these takes four bytes when the bar writes it.
        format!("{{ x = '{}' }}", "\u{1}".repeat(VARS_SIZE / 2)),
        format!("{{ x = {{{}}} }}", "1,".repeat(VARS_ENTRIES)),
        format!("{{ x = {}{} }}", "{".repeat(33), "}".repeat(33)),
    ]
}

#[test]
fn a_file_that_is_no_data_is_left_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    for text in no_data() {
        edit_by_hand(dir, &text);
        let (mut a, warning) = Session::open(dir);
        assert!(a.base.is_empty());
        assert!(warning.unwrap().contains("vars.luau is not used: "));
        // Once is enough, and what changed meanwhile waits.
        a.change(&[("x", "1"), ("y", "1")]);
        for _ in 0..3 {
            let answer = a.exchange(true);
            assert_eq!((answer.warning, answer.is_done), (None, false));
        }
        assert_eq!(read(dir), text);
        // Whatever the repaired file has is news to this session.
        edit_by_hand(dir, "{ x = 5 }");
        assert_eq!(a.save(&[]), "{x = 5, y = 1}");
        assert_eq!(a.save(&[("x", "7")]), "{x = 7, y = 1}");
    }
}

#[test]
fn a_running_session_goes_on_from_what_it_saw_before_the_file_broke() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mut a = Session::start(dir);
    a.save(&[("x", "1"), ("y", "1"), ("z", "1")]);
    edit_by_hand(dir, "{ x = 1, y = ");
    a.change(&[("x", "2"), ("y", "2"), ("z", "2")]);
    // An editor may be in the middle of saving, so the first look says nothing.
    let first = a.exchange(true);
    assert_eq!((first.warning, &first.file), (None, &a.base));
    let second = a.exchange(true);
    assert!(second.warning.unwrap().contains("vars.luau is not used: "));
    assert_eq!(a.exchange(true).warning, None);
    assert_eq!(a.changes.len(), 3);
    edit_by_hand(dir, "{ x = 1, y = 5 }");
    assert_eq!(a.save(&[]), "{x = 2, y = 5}");
    // It is said again when it happens again.
    edit_by_hand(dir, "{");
    a.exchange(true);
    assert!(a.exchange(true).warning.is_some());
}

#[test]
fn a_file_that_is_gone_takes_the_variables_with_it() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mut a = Session::start(dir);
    a.save(&[("x", "1"), ("y", "1")]);
    fs::remove_dir_all(dir.join("skin")).unwrap();
    // Nothing is written between the two looks.
    a.change(&[("x", "2"), ("new", "1")]);
    let first = a.exchange(true);
    assert_eq!(written(&first.file), "{x = 1, y = 1}");
    assert!(!first.is_done && !file(dir).exists());
    assert_eq!(a.save(&[]), "{new = 1}");
    assert_eq!(found(dir), "{new = 1}");

    // One look without the file is nothing, however often it happens.
    for _ in 0..3 {
        let text = read(dir);
        fs::remove_file(file(dir)).unwrap();
        assert_eq!(a.look(), "{new = 1}");
        edit_by_hand(dir, &text);
        assert_eq!(a.look(), "{new = 1}");
    }
}

#[test]
fn an_empty_file_that_is_gone_is_no_new_one_at_once() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    edit_by_hand(dir, "{}");
    let mut a = Session::start(dir);
    fs::remove_file(file(dir)).unwrap();
    a.change(&[("x", "1")]);
    assert!(!a.exchange(true).is_done && !file(dir).exists());
    assert_eq!(a.save(&[]), "{x = 1}");
}

#[test]
fn missing_and_broken_are_not_two_of_a_kind() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mut a = Session::start(dir);
    for _ in 0..3 {
        edit_by_hand(dir, "{");
        assert_eq!(a.look(), "{}");
        fs::remove_file(file(dir)).unwrap();
        assert_eq!(a.look(), "{}");
    }
    a.save(&[("x", "1")]);
    for _ in 0..3 {
        fs::remove_file(file(dir)).unwrap();
        assert_eq!(a.look(), "{x = 1}");
        edit_by_hand(dir, "{");
        assert_eq!(a.look(), "{x = 1}");
    }
}

#[test]
fn a_held_lock_puts_the_save_off() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (mut a, mut b) = (Session::start(dir), Session::start(dir));
    a.save(&[("x", "1")]);
    b.look();
    a.save(&[("y", "1")]);
    let lock = FileLock::acquire(&dir.join("skin").join("vars.lock"), Duration::from_secs(2));
    let start = Instant::now();
    b.change(&[("x", "2")]);
    let answer = b.exchange(true);
    assert!(start.elapsed() < Duration::from_secs(1));
    assert!(!answer.has_written && !answer.is_done);
    // What others changed comes all the same.
    assert_eq!(written(&answer.file), "{x = 1, y = 1}");
    assert_eq!(found(dir), "{x = 1, y = 1}");
    drop(lock.unwrap());
    // On Unix a child of another test may hold it a moment longer.
    let until = Instant::now() + Duration::from_secs(5);
    while b.save(&[]) != "{x = 2, y = 1}" {
        assert!(Instant::now() < until);
    }
    assert_eq!(found(dir), "{x = 2, y = 1}");
}

/// Lets nobody replace the file of the variables in the folder `dir`, until the end of what it
/// returns.
#[cfg(windows)]
fn hold(dir: &Path) -> fs::File {
    // Others may read and write it, and not delete it.
    let mut file = fs::File::options();
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut file, 3);
    file.read(true).open(dir.join("vars.luau")).unwrap()
}

#[cfg(unix)]
struct Held(std::path::PathBuf);

#[cfg(unix)]
fn let_write(dir: &Path, mode: u32) {
    let mode = std::os::unix::fs::PermissionsExt::from_mode(mode);
    fs::set_permissions(dir, mode).unwrap();
}

#[cfg(unix)]
impl Drop for Held {
    fn drop(&mut self) {
        let_write(&self.0, 0o700);
    }
}

#[cfg(unix)]
fn hold(dir: &Path) -> Held {
    let_write(dir, 0o500);
    Held(dir.into())
}

#[test]
fn a_save_that_fails_leaves_the_file_whole() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (mut a, mut b) = (Session::start(dir), Session::start(dir));
    a.save(&[("x", "1")]);
    let held = hold(&dir.join("skin"));
    b.change(&[("y", "1")]);
    let answer = b.exchange(true);
    assert!(
        answer
            .warning
            .unwrap()
            .contains("vars.luau is not written: ")
    );
    assert_eq!(written(&answer.file), "{x = 1}");
    assert_eq!(b.exchange(true).warning, None);
    assert_eq!(found(dir), "{x = 1}");
    drop(held);
    let files = fs::read_dir(dir.join("skin")).unwrap().count();
    assert_eq!(files, 2, "the half written file is left");
    assert_eq!(b.save(&[]), "{x = 1, y = 1}");
    assert_eq!(found(dir), "{x = 1, y = 1}");
}

#[test]
fn what_cannot_be_deleted_is_told() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("skin");
    let inner = dir.join("inner");
    fs::create_dir_all(&inner).unwrap();
    fs::write(inner.join("vars.luau"), "").unwrap();
    let held = hold(&inner);
    delete(&dir).unwrap_err();
    assert!(inner.join("vars.luau").exists());
    drop(held);
    delete(&dir).unwrap();
    assert!(!dir.exists());
}
