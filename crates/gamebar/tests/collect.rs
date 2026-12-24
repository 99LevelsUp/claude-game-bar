//! Versions that nobody runs any more are removed, and no others.

mod release;

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gamebar::identity::BIN_DIR;
use gamebar::install::folders::collect;
use gamebar::install::pins::{Pin, last_use};
use gamebar::install::{Record, ensure_owner_only};
use release::{add, empty_install, lock};

const DAY: u64 = 24 * 60 * 60;

fn millis(at: SystemTime) -> i64 {
    at.duration_since(UNIX_EPOCH).unwrap().as_millis() as i64
}

fn in_days(days: u64) -> i64 {
    millis(SystemTime::now() + Duration::from_secs(days * DAY))
}

fn version(dir: &Path, version: &str) -> PathBuf {
    add(dir, version, b"x").parent().unwrap().to_owned()
}

/// Makes a pin file of a bar that started `days` ago and ended.
fn ended(folder: &Path, pid: u32, days: u64) -> PathBuf {
    let dir = folder.join("pins");
    ensure_owner_only(&dir).unwrap();
    let path = dir.join(format!("{pid}.lock"));
    let at = SystemTime::now() - Duration::from_secs(days * DAY);
    File::create(&path).unwrap().set_modified(at).unwrap();
    path
}

#[test]
fn a_version_unused_for_a_month_is_removed_and_one_in_use_is_not() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = empty_install(tmp.path());
    let old = version(&dir, "4.0.0");
    let used = version(&dir, "4.0.1");
    let current = version(&dir, "4.0.2");
    let unknown = dir.join(BIN_DIR).join("notes");
    let aside = dir.join(BIN_DIR).join(".aside-0");
    for made in [&unknown, &aside] {
        ensure_owner_only(made).unwrap();
    }
    Record {
        current: Some(current.file_name().unwrap().to_str().unwrap().into()),
        highest: Some("4.0.2".into()),
        ..Record::default()
    }
    .write(&dir)
    .unwrap();
    let pin = Pin::take(&used).unwrap();
    let left = [ended(&current, 1, 3), ended(&current, 2, 2)];

    assert!(collect(&dir, in_days(29)).unwrap().is_empty());
    assert!(!aside.exists() && old.exists());
    assert!(!left[0].exists(), "a file of a bar that ended piles up");
    // Once a day is enough.
    version(&dir, "3.0.0");
    ensure_owner_only(&aside).unwrap();
    assert!(collect(&dir, in_days(29) + 1000).unwrap().is_empty());
    assert!(aside.exists());

    let mut removed = collect(&dir, in_days(31)).unwrap();
    removed.sort();
    assert_eq!(removed.len(), 2, "{removed:?}");
    assert!(removed[0].starts_with("3.0.0-") && removed[1].starts_with("4.0.0-"));
    assert!(!old.exists() && !aside.exists());
    assert!(used.exists() && current.exists() && unknown.exists());
    let record = Record::read(&dir);
    assert_eq!(record.highest.as_deref(), Some("4.0.2"));

    drop(pin);
    assert_eq!(collect(&dir, in_days(33)).unwrap().len(), 1);
    assert!(!used.exists() && current.exists());
}

#[test]
fn nothing_is_removed_while_somebody_else_writes_the_install() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = empty_install(tmp.path());
    let old = version(&dir, "4.0.0");
    let held = lock(&dir);
    assert!(collect(&dir, in_days(31)).is_err());
    assert!(old.exists());
    drop(held);
    assert_eq!(collect(&dir, in_days(31)).unwrap().len(), 1);
}

#[test]
fn the_newest_start_is_the_last_use() {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("v");
    ensure_owner_only(&folder).unwrap();
    let days_ago = |days| SystemTime::now() - Duration::from_secs(days * DAY);
    let placed = days_ago(50);
    assert_eq!(last_use(&folder, placed), Some(placed));

    let files = [
        ended(&folder, 1, 40),
        ended(&folder, 2, 9),
        ended(&folder, 3, 20),
    ];
    let at = fs::metadata(&files[1]).unwrap().modified().unwrap();
    assert_eq!(last_use(&folder, placed), Some(at));
    // Those of bars that ended long ago do not pile up.
    let there = files.each_ref().map(|f| f.exists());
    assert_eq!(there, [false, true, false]);

    let mine = ended(&folder, std::process::id(), 40);
    let pin = Pin::take(&folder).unwrap();
    assert_eq!(last_use(&folder, placed), None);
    assert!(mine.exists());
    drop(pin);
    assert!(last_use(&folder, placed).unwrap() > days_ago(1));
}
