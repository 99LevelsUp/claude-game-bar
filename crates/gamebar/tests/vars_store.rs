//! The variables of a skin on disk, shared by several processes: each is a store of its own here.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::path::Path;
use std::time::{Duration, Instant, UNIX_EPOCH};

use gamebar::lock::FileLock;
use gamebar::vars_store::{Clock, Saved, VarsStore};
use gamebar_core::lua::{Edit, Key, Literal, VARS_ENTRIES, VARS_LEVELS, VARS_SIZE, parse};

/// The time of the first frame, in seconds since the epoch.
const START: f64 = 1_800_000_000.0;
const DAY: f64 = 24.0 * 3600.0;

fn clock(now: f64) -> Clock {
    Clock {
        now,
        unix: START + now,
    }
}

fn data(text: &str) -> Literal {
    parse(text.as_bytes(), 40, usize::MAX).unwrap()
}

/// A process with its store.
struct Session(VarsStore);

fn written(values: &BTreeMap<Key, Literal>) -> String {
    Literal::Table(values.clone()).write()
}

impl Session {
    /// A session that starts at `now`, and the values it starts with.
    fn start(dir: &Path, now: f64) -> (Session, String) {
        let (store, values, warning) = VarsStore::open(dir.join("skin"), clock(now));
        assert_eq!(warning, None);
        (Session(store), written(&values))
    }

    /// Saves changes, each with its time, at `now`.
    fn save(&mut self, edits: &[(&str, &str, f64)], now: f64) -> Saved {
        let edit = |(key, value, at): &(&str, &str, f64)| Edit {
            key: Key::from(*key),
            value: (*value != "nil").then(|| data(value)),
            at: *at,
        };
        self.0.save(edits.iter().map(edit).collect(), clock(now))
    }

    /// What the save brought from others.
    fn taken(&mut self, edits: &[(&str, &str, f64)], now: f64) -> String {
        let saved = self.save(edits, now);
        assert_eq!(saved.warning, None);
        let one = |(key, value): (&Key, &Option<Literal>)| {
            let value = value.as_ref().map_or("nil".into(), |v| v.write());
            format!("{key}={value}")
        };
        saved.taken.iter().map(one).collect::<Vec<_>>().join(" ")
    }
}

fn file(dir: &Path) -> std::path::PathBuf {
    dir.join("skin").join("vars.luau")
}

fn read(dir: &Path) -> String {
    fs::read_to_string(file(dir)).unwrap()
}

/// Writes the file as an editor would, at `now`.
fn edit_by_hand(dir: &Path, text: &str, now: f64) {
    fs::create_dir_all(dir.join("skin")).unwrap();
    fs::write(file(dir), text).unwrap();
    let file = File::options().write(true).open(file(dir)).unwrap();
    let at = UNIX_EPOCH + Duration::from_secs_f64(START + now);
    file.set_modified(at).unwrap();
}

/// The values that a session which starts at `now` finds.
fn found(dir: &Path, now: f64) -> String {
    Session::start(dir, now).1
}

#[test]
fn changes_of_two_processes_come_together() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (mut a, none) = Session::start(dir, 0.0);
    let (mut b, _) = Session::start(dir, 0.0);
    assert_eq!(none, "{}");
    // Nothing changed, nothing is made.
    assert_eq!(a.taken(&[], 0.5), "");
    assert!(!dir.join("skin").exists());

    assert_eq!(a.taken(&[("x", "1", 1.0), ("both", "'a'", 3.0)], 4.0), "");
    let taken = b.taken(&[("y", "{ 2, k = true }", 2.0), ("both", "'b'", 2.0)], 5.0);
    assert_eq!(taken, "both=\"a\" x=1");
    assert_eq!(a.taken(&[], 6.0), "y={2, k = true}");
    let all = "{both = \"a\", x = 1, y = {2, k = true}}";
    assert_eq!(found(dir, 7.0), all);
    // Each is told only once.
    assert_eq!((a.taken(&[], 8.0), b.taken(&[], 8.0)), Default::default());

    assert_eq!(b.taken(&[("both", "'b'", 9.0)], 9.0), "");
    assert_eq!(a.taken(&[("both", "'a'", 8.5)], 10.0), "both=\"b\"");
    // Of two at the same time the later save stays.
    assert_eq!(b.taken(&[("both", "'c'", 9.0)], 11.0), "");
    assert_eq!(a.taken(&[], 12.0), "both=\"c\"");
}

#[test]
fn the_deepest_value_reads_back() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut a, _) = Session::start(tmp.path(), 0.0);
    let deep = "{".repeat(VARS_LEVELS) + &"}".repeat(VARS_LEVELS);
    a.taken(&[("deep", &deep, 0.0)], 0.0);
    assert_eq!(found(tmp.path(), 1.0), format!("{{deep = {deep}}}"));
}

#[test]
fn the_file_can_be_read_by_its_user() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut a, _) = Session::start(tmp.path(), 0.0);
    a.taken(&[("size", "7", 0.25), ("list", "{ 1, 2 }", 1.0)], 1.0);
    a.taken(&[("size", "nil", 2.0)], 2.0);
    assert_eq!(
        read(tmp.path()),
        "{\n\tchanged = {\n\t\tlist = 1800000001000,\n\t\tsize = 1800000002000,\n\t},\n\
         \tvalues = {\n\t\tlist = {1, 2},\n\t},\n}\n"
    );
}

#[test]
fn a_removed_variable_stays_removed() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (mut a, _) = Session::start(dir, 0.0);
    a.taken(&[("x", "1", 0.0), ("y", "1", 0.0)], 0.0);
    let (mut b, _) = Session::start(dir, 1.0);

    a.taken(&[("x", "nil", 10.0)], 10.0);
    a.taken(&[("y", "2", 20.0)], 20.0);
    assert_eq!(b.taken(&[("x", "5", 9.0)], 21.0), "x=nil y=2");
    assert_eq!(found(dir, 22.0), "{y = 2}");

    // Its time is forgotten after 30 days, with the next change that is written.
    a.taken(&[("y", "3", 29.0 * DAY)], 29.0 * DAY);
    assert!(read(dir).contains("x = "));
    a.taken(&[("y", "4", 31.0 * DAY)], 31.0 * DAY);
    assert!(!read(dir).contains("x = "));
    // Nor is it new to anyone that it is gone.
    assert_eq!(b.taken(&[], 32.0 * DAY), "y=4");
}

#[test]
fn a_change_by_hand_counts_from_when_it_was_written() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (mut a, _) = Session::start(dir, 0.0);
    a.taken(&[("x", "1", 1.0), ("y", "1", 1.0), ("z", "1", 1.0)], 1.0);
    let (mut b, _) = Session::start(dir, 2.0);
    let (mut c, _) = Session::start(dir, 2.0);

    let by_hand = read(dir)
        .replace("x = 1,", "x = 'hand',")
        .replace("\t\tz = 1,\n", "\t\tnew = 1,\n");
    edit_by_hand(dir, &by_hand, 10.0);
    // Another one's save gives the change its time.
    assert_eq!(a.taken(&[("y", "2", 11.0)], 11.0), "new=1 x=\"hand\" z=nil");
    assert_eq!(
        b.taken(&[("x", "2", 9.0), ("z", "2", 9.0)], 12.0),
        "new=1 x=\"hand\" y=2 z=nil"
    );
    assert_eq!(c.taken(&[("x", "3", 13.0)], 13.0), "new=1 y=2 z=nil");
    assert_eq!(found(dir, 14.0), "{new = 1, x = 3, y = 2}");
}

#[test]
fn a_time_to_come_does_not_win_for_ever() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    edit_by_hand(dir, "{ values = { x = 1 }, changed = { x = 9e15 } }", 0.0);
    let (mut a, values) = Session::start(dir, 1.0);
    assert_eq!(values, "{x = 1}");
    assert_eq!(a.taken(&[("x", "2", 2.0)], 2.0), "");
    assert_eq!(found(dir, 3.0), "{x = 2}");
}

#[test]
fn a_file_that_is_no_data_is_left_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    for text in [
        "{ values = { x = os.exit() } }",
        "return { values = {} }",
        "{ x = 1 }",
        "{ values = 1 }",
        "",
        &format!("{{ values = {{ '{}' }} }}", "x".repeat(VARS_SIZE)),
        &format!("{{ values = {{ {{{}}} }} }}", "1,".repeat(VARS_ENTRIES)),
        &format!("{{ changed = {{{}}} }}", "1,".repeat(2 * VARS_ENTRIES + 2)),
    ] {
        edit_by_hand(dir, text, 0.0);
        let (store, values, warning) = VarsStore::open(dir.join("skin"), clock(1.0));
        let mut a = Session(store);
        assert!(values.is_empty());
        assert!(warning.unwrap().contains("vars.luau is not used: "));
        // Once is enough, and what changed meanwhile waits.
        let saved = a.save(&[("y", "1", 2.0)], 2.0);
        assert_eq!(saved, Saved::default());
        assert_eq!(read(dir), text);

        edit_by_hand(dir, "{ values = { x = 1 } }", 3.0);
        assert_eq!(a.taken(&[], 4.0), "x=1");
        assert_eq!(found(dir, 5.0), "{x = 1, y = 1}");
        edit_by_hand(dir, text, 6.0);
        assert!(a.save(&[], 7.0).warning.is_some());
    }
}

#[test]
fn a_deleted_folder_takes_the_values_with_it() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (mut a, _) = Session::start(dir, 0.0);
    a.taken(&[("x", "1", 0.0), ("y", "1", 0.0)], 0.0);
    fs::remove_dir_all(dir.join("skin")).unwrap();
    assert_eq!(a.taken(&[], 1.0), "x=nil y=nil");
    a.taken(&[("y", "2", 2.0)], 2.0);
    assert_eq!(found(dir, 3.0), "{y = 2}");
    // What changed here meanwhile is not gone.
    fs::remove_dir_all(dir.join("skin")).unwrap();
    assert_eq!(a.taken(&[("y", "3", 4.0)], 4.0), "");
    assert_eq!(found(dir, 5.0), "{y = 3}");
}

#[test]
fn a_held_lock_puts_the_save_off() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (mut a, _) = Session::start(dir, 0.0);
    a.taken(&[("x", "1", 0.0)], 0.0);
    let lock = FileLock::acquire(&dir.join("skin").join("vars.lock"), Duration::from_secs(2));
    let start = Instant::now();
    assert_eq!(a.taken(&[("x", "2", 1.0)], 1.0), "");
    assert!(start.elapsed() < Duration::from_secs(1));
    assert_eq!(found(dir, 1.0), "{x = 1}");
    drop(lock.unwrap());
    // On Unix a child of another test may hold it a moment longer.
    let until = Instant::now() + Duration::from_secs(5);
    while found(dir, 2.0) != "{x = 2}" {
        assert!(Instant::now() < until);
        a.taken(&[], 2.0);
    }
}

#[test]
fn a_save_that_fails_leaves_the_file_whole() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (mut a, _) = Session::start(dir, 0.0);
    let (mut b, _) = Session::start(dir, 0.0);
    a.taken(&[("x", "1", 0.0)], 0.0);
    // Where the new file is written before it takes the place of the old one.
    let half = dir
        .join("skin")
        .join(format!("vars.luau.{}.tmp", std::process::id()));
    fs::create_dir(&half).unwrap();
    let saved = b.save(&[("y", "1", 1.0)], 1.0);
    assert!(saved.warning.is_some());
    assert_eq!(
        saved.taken.len(),
        1,
        "what others changed comes all the same"
    );
    assert_eq!(b.save(&[], 2.0), Saved::default());
    assert_eq!(found(dir, 2.0), "{x = 1}");
    fs::remove_dir(&half).unwrap();
    assert_eq!(b.taken(&[], 3.0), "");
    assert_eq!(found(dir, 3.0), "{x = 1, y = 1}");
}

#[test]
fn a_variable_that_came_and_went_unsaved_leaves_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (mut a, _) = Session::start(dir, 0.0);
    a.taken(&[("x", "1", 0.0)], 0.0);
    let good = read(dir);
    fs::write(file(dir), "broken").unwrap();
    assert!(
        a.save(&[("came", "1", 1.0), ("x", "2", 1.0)], 1.0)
            .warning
            .is_some()
    );
    a.save(&[("came", "nil", 2.0)], 2.0);
    fs::write(file(dir), good).unwrap();
    a.save(&[], 3.0);
    let text = read(dir);
    assert!(text.contains("x = 2") && !text.contains("came"), "{text}");
}

#[test]
fn removed_variables_never_fill_the_file() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (mut a, _) = Session::start(dir, 0.0);
    // The oldest one has the last name.
    let long = |n: usize| format!("k{:02}{}", 99 - n, "x".repeat(50_000));
    let half = VARS_SIZE / 2;
    a.taken(&[("v", &format!("'{}'", "v".repeat(half)), 0.0)], 0.0);
    for n in 0..30 {
        let at = n as f64;
        a.taken(&[(&long(n), "1", at)], at);
        a.taken(&[(&long(n), "nil", at + 0.5)], at + 0.5);
    }
    let text = read(dir);
    assert!(text.len() <= VARS_SIZE);
    let is_there = |n| text.contains(&long(n));
    assert!(
        !is_there(0) && is_there(29) && is_there(22),
        "the oldest go first"
    );

    // Values that do not fit together are not written, and said once.
    let (mut b, _) = Session::start(dir, 40.0);
    let large = format!("'{}'", "w".repeat(half));
    let saved = b.save(&[("w", &large, 40.0)], 40.0);
    assert!(saved.warning.unwrap().contains("it would be over"));
    assert_eq!(read(dir), text);
}

#[test]
fn no_more_deletions_are_forgotten_than_must_be() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (mut a, _) = Session::start(dir, 0.0);
    let mut save = |value: Option<Literal>, at: f64| {
        let edit = |n| Edit {
            key: Key::Index(n),
            value: value.clone(),
            // The first one is the oldest.
            at: at + n as f64 / 1000.0,
        };
        let saved = a.0.save((1..=1000).map(edit).collect(), clock(at + 1.0));
        assert_eq!(saved.warning, None);
    };
    save(Some(Literal::Flag(true)), 0.0);
    save(None, 2.0);
    a.taken(&[("v", "'x'", 4.0)], 4.0);
    // More than there is room for, by one line and a half.
    let long = "x".repeat(VARS_SIZE - read(dir).len() + 1 + 34);
    a.taken(&[("v", &format!("'{long}'"), 5.0)], 5.0);
    let text = read(dir);
    assert!(text.len() <= VARS_SIZE && text.contains(&long));
    assert!(!text.contains("[1] = ") && !text.contains("[2] = "));
    assert!(text.contains("[3] = "));
}

#[test]
fn a_file_with_as_many_entries_as_there_may_be_reads_back() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (mut a, _) = Session::start(dir, 0.0);
    let most = VARS_ENTRIES as i64;
    let mut save = |keys: std::ops::RangeInclusive<i64>, value: Option<Literal>, at: f64| {
        let edit = |n| Edit {
            key: Key::Index(n),
            value: value.clone(),
            // The first ones are the newest.
            at: at + (2 * most + 1 - n) as f64 / 1e3,
        };
        a.0.save(keys.map(edit).collect(), clock(at + 25.0)).warning
    };
    let one = || Some(Literal::Flag(true));
    assert_eq!(save(1..=most, one(), 0.0), None);
    assert_eq!(Session::start(dir, 26.0).1.matches("true").count(), 10_000);
    // Each removed one is still there beside the new ones, but for the oldest.
    assert_eq!(save(1..=most, None, 30.0), None);
    assert_eq!(save(most + 1..=2 * most - 5, one(), 60.0), None);
    assert_eq!(found(dir, 86.0).matches("true").count(), 9_995);
    let text = read(dir);
    let is_there = |n: i64| text.contains(&format!("[{n}] = "));
    assert!(is_there(5) && !is_there(6));

    // One too many is not written.
    let warning = save(2 * most - 4..=2 * most + 1, one(), 90.0);
    assert!(warning.unwrap().contains("would have over 10000 entries"));
    assert_eq!(read(dir), text);
}

#[test]
fn a_change_waits_until_there_is_room_for_it() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (mut a, _) = Session::start(dir, 0.0);
    let (mut b, _) = Session::start(dir, 0.0);
    let list = |n| format!("{{{}}}", "1,".repeat(n));
    b.taken(&[("y", &list(6000), 1.0)], 1.0);
    let full = a.save(&[("x", &list(6000), 2.0)], 2.0);
    assert!(full.warning.is_some() && full.taken.len() == 1);
    // It is too much still, and said already.
    let full = a.save(&[("y", &list(5000), 3.0)], 3.0);
    assert_eq!(full, Saved::default());
    a.taken(&[("y", &list(3000), 4.0)], 4.0);
    assert_eq!(found(dir, 5.0).matches('1').count(), 9000);

    // So does one that became smaller and is too large all the same.
    let large = |n| format!("{{'{}', {n}}}", "\u{1}".repeat(300_000));
    let warning = a.save(&[("z", &large(1), 6.0)], 6.0).warning;
    assert!(warning.unwrap().contains("it would be over"));
    a.taken(&[("z", "2", 7.0)], 7.0);
    assert!(found(dir, 8.0).ends_with("z = 2}"));
}

#[test]
fn a_variable_deleted_by_hand_is_not_brought_back_by_an_older_change() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (mut a, _) = Session::start(dir, 0.0);
    a.taken(&[("x", "1", 1.0), ("y", "1", 1.0), ("z", "1", 1.0)], 1.0);
    let (mut b, _) = Session::start(dir, 2.0);
    // Its time is gone as well.
    edit_by_hand(dir, "{ values = { z = 1 } }", 10.0);
    assert_eq!(b.taken(&[("x", "2", 9.0), ("y", "2", 11.0)], 12.0), "x=nil");
    assert_eq!(b.taken(&[], 13.0), "");
    assert_eq!(found(dir, 14.0), "{y = 2, z = 1}");
}

#[test]
fn a_file_that_can_be_read_again_wins_over_what_was_changed_without_it() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    edit_by_hand(dir, "{ values = { x = 5, ", 1.0);
    let (store, values, warning) = VarsStore::open(dir.join("skin"), clock(2.0));
    assert!(values.is_empty() && warning.is_some());
    let mut a = Session(store);
    a.save(&[("x", "1", 3.0), ("y", "1", 3.0)], 3.0);
    let changed = (START * 1000.0) as i64;
    edit_by_hand(
        dir,
        &format!("{{ values = {{ x = 5 }}, changed = {{ x = {changed} }} }}"),
        4.0,
    );
    assert_eq!(a.taken(&[], 5.0), "x=5");
    assert_eq!(found(dir, 6.0), "{x = 5, y = 1}");
    // From now on its changes count like any other's.
    a.taken(&[("x", "7", 7.0)], 7.0);
    assert_eq!(found(dir, 8.0), "{x = 7, y = 1}");
}
