//! The install record, the install lock and the version folders. Every test works in its own
//! temporary user directory and never touches a real settings file or install.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

use gamebar::identity::{self, BIN_DIR};
use gamebar::install::{self, Record, Switched, Wiring, folders};
use gamebar::ipc;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// An install directory with its `bin` folder and the named version folders, all owner-only.
fn new_install(user: &Path, id: &str, folders: &[&str]) -> PathBuf {
    let installs = user.join(identity::INSTALLS_DIR);
    install::ensure_owner_only(&installs).unwrap();
    let dir = identity::install_dir(user, id);
    install::ensure_owner_only(&dir).unwrap();
    install::ensure_owner_only(&dir.join(BIN_DIR)).unwrap();
    for f in folders {
        install::ensure_owner_only(&dir.join(BIN_DIR).join(f)).unwrap();
    }
    dir
}

fn exe_in(install_dir: &Path, folder: &str) -> PathBuf {
    install_dir
        .join(BIN_DIR)
        .join(folder)
        .join("claude-game-bar.exe")
}

/// A settings file whose statusLine and one hook run the binary in the named folders.
fn write_settings(file: &Path, install_dir: &Path, statusline: &str, hook: &str) -> Wiring {
    let tick = format!("{} tick", exe_in(install_dir, statusline).display());
    let stop = format!("{} hook Stop", exe_in(install_dir, hook).display());
    let json = serde_json::json!({
        "statusLine": { "type": "command", "command": tick },
        "hooks": { "Stop": [ { "hooks": [ { "type": "command", "command": stop } ] } ] }
    });
    fs::write(file, serde_json::to_string_pretty(&json).unwrap()).unwrap();
    Wiring {
        file: file.to_path_buf(),
        commands: vec![tick, stop],
    }
}

fn age(path: &Path, by: Duration) {
    let f = fs::File::options().write(true).open(path).unwrap();
    f.set_modified(SystemTime::now() - by).unwrap();
}

fn folded(names: &[&str]) -> HashSet<String> {
    names.iter().map(|n| folders::fold(n)).collect()
}

#[test]
fn one_install_keeps_its_id_across_versions() {
    let user = tempfile::tempdir().unwrap();
    let dir = identity::install_dir(user.path(), "0123456789");
    let old = identity::of_exe(&exe_in(&dir, "4.0.0-aaaaaaaaaa"));
    let new = identity::of_exe(&exe_in(&dir, "4.0.1-bbbbbbbbbb"));
    assert_eq!(old.id, "0123456789");
    assert_eq!(old.id, new.id);
    assert_eq!(
        old.placed.as_ref().unwrap().install_dir,
        new.placed.as_ref().unwrap().install_dir
    );
    assert_eq!(new.placed.unwrap().folder, "4.0.1-bbbbbbbbbb");
    let rt = user.path().join("rt");
    assert_eq!(
        ipc::endpoint_name(&old.id, &rt),
        ipc::endpoint_name(&new.id, &rt)
    );
}

#[test]
fn a_checkout_an_npm_and_a_standalone_install_stay_apart() {
    let base = tempfile::tempdir().unwrap();
    let roots = [
        base.path().join("checkout"),
        base.path()
            .join("npm")
            .join("node_modules")
            .join("claude-game-bar"),
        base.path().join("standalone"),
    ];
    let ids: Vec<String> = roots.iter().map(|r| identity::install_id(r)).collect();
    let rt = base.path().join("rt");
    let endpoints: HashSet<String> = ids.iter().map(|id| ipc::endpoint_name(id, &rt)).collect();
    let dirs: HashSet<PathBuf> = ids
        .iter()
        .map(|id| identity::install_dir(base.path(), id))
        .collect();
    assert_eq!(ids.iter().collect::<HashSet<_>>().len(), 3);
    assert_eq!(endpoints.len(), 3);
    assert_eq!(dirs.len(), 3);
    // A binary outside any install directory takes its own folder's id.
    let built = identity::of_exe(&roots[0].join("target").join("release").join("x.exe"));
    assert!(built.placed.is_none());
    assert_eq!(
        built.id,
        identity::install_id(&roots[0].join("target").join("release"))
    );
}

#[test]
fn only_a_well_formed_install_id_places_a_binary() {
    let user = tempfile::tempdir().unwrap();
    let bad = user
        .path()
        .join(identity::INSTALLS_DIR)
        .join("not-an-id!")
        .join(BIN_DIR)
        .join("4.0.0-aaaaaaaaaa")
        .join("claude-game-bar.exe");
    let me = identity::of_exe(&bad);
    assert!(me.placed.is_none());
    assert!(identity::is_install_id(&me.id));
}

#[test]
fn garbage_collection_never_leaves_its_own_install() {
    let user = tempfile::tempdir().unwrap();
    let a = new_install(user.path(), "aaaaaaaaaa", &["1.0.0-old"]);
    let b = new_install(user.path(), "bbbbbbbbbb", &["1.0.0-old"]);
    for dir in [&a, &b] {
        let folder = dir.join(BIN_DIR).join("1.0.0-old");
        install::touch_stamp(&folder, SystemTime::now()).unwrap();
        age(&folder.join(folders::STAMP_FILE), 40 * DAY);
    }
    let removed = install::collect_garbage(&a, &HashSet::new(), SystemTime::now()).unwrap();
    assert_eq!(removed, vec!["1.0.0-old".to_string()]);
    assert!(!a.join(BIN_DIR).join("1.0.0-old").exists());
    assert!(b.join(BIN_DIR).join("1.0.0-old").exists());
}

#[test]
fn a_folder_in_use_or_used_lately_is_kept_and_an_old_one_goes() {
    let user = tempfile::tempdir().unwrap();
    let names = ["v0-old", "v1-recent", "v2-prev", "v3-cur", "vh-hook"];
    let dir = new_install(user.path(), "cccccccccc", &names);
    for n in names {
        let folder = dir.join(BIN_DIR).join(n);
        install::touch_stamp(&folder, SystemTime::now()).unwrap();
        if n != "v1-recent" {
            age(&folder.join(folders::STAMP_FILE), 40 * DAY);
        }
    }
    let settings = user.path().join("settings.json");
    let record = Record {
        current: Some("v3-cur".into()),
        previous: Some("v2-prev".into()),
        settings: vec![write_settings(&settings, &dir, "v3-cur", "vh-hook")],
        ..Record::default()
    };
    let keep = record.folders_in_use(&dir);
    assert_eq!(keep, folded(&["v3-cur", "v2-prev", "vh-hook"]));
    let removed = install::collect_garbage(&dir, &keep, SystemTime::now()).unwrap();
    assert_eq!(removed, vec!["v0-old".to_string()]);
    for kept in ["v1-recent", "v2-prev", "v3-cur", "vh-hook"] {
        assert!(dir.join(BIN_DIR).join(kept).exists(), "{kept} was removed");
    }
}

#[test]
fn a_stamp_is_written_only_when_it_has_aged() {
    let user = tempfile::tempdir().unwrap();
    let dir = new_install(user.path(), "dddddddddd", &["v1"]);
    let folder = dir.join(BIN_DIR).join("v1");
    let now = SystemTime::now();
    assert!(install::touch_stamp(&folder, now).unwrap());
    assert!(!install::touch_stamp(&folder, now).unwrap());
    age(
        &folder.join(folders::STAMP_FILE),
        folders::STAMP_REFRESH + DAY,
    );
    assert!(install::touch_stamp(&folder, now).unwrap());
}

#[test]
fn a_stamp_from_the_future_counts_as_fresh() {
    let user = tempfile::tempdir().unwrap();
    let dir = new_install(user.path(), "3d3d3d3d3d", &["v1"]);
    let folder = dir.join(BIN_DIR).join("v1");
    let now = SystemTime::now();
    assert!(install::touch_stamp(&folder, now).unwrap());
    let f = fs::File::options()
        .write(true)
        .open(folder.join(folders::STAMP_FILE))
        .unwrap();
    f.set_modified(now + DAY).unwrap();
    assert!(!install::touch_stamp(&folder, now).unwrap());
}

/// A switch that stops between the settings write and the record update.
fn crashed_switch(dir: &Path, settings: &Path, reached_settings: bool) {
    let result = install::switch(dir, "v2", &[settings.to_path_buf()], |_| {
        if reached_settings {
            write_settings(settings, dir, "v2", "v2");
        }
        Err(io::Error::other("the process died here"))
    });
    assert!(result.is_err());
    assert_eq!(Record::read(dir).pending.as_deref(), Some("v2"));
}

#[test]
fn a_switch_cut_short_after_the_settings_write_is_settled_at_the_next_start() {
    let user = tempfile::tempdir().unwrap();
    let dir = new_install(user.path(), "eeeeeeeeee", &["v1", "v2"]);
    let settings = user.path().join("settings.json");
    let wiring = write_settings(&settings, &dir, "v1", "v1");
    Record {
        current: Some("v1".into()),
        settings: vec![wiring],
        ..Record::default()
    }
    .write(&dir)
    .unwrap();

    crashed_switch(&dir, &settings, true);
    let settled = install::reconcile(&dir).unwrap();
    assert_eq!(settled.current.as_deref(), Some("v2"));
    assert_eq!(settled.previous.as_deref(), Some("v1"));
    assert_eq!(settled.pending, None);
    assert_eq!(Record::read(&dir), settled);
}

#[test]
fn a_switch_cut_short_before_the_settings_write_keeps_the_old_version() {
    let user = tempfile::tempdir().unwrap();
    let dir = new_install(user.path(), "ffffffffff", &["v1", "v2"]);
    let settings = user.path().join("settings.json");
    let wiring = write_settings(&settings, &dir, "v1", "v1");
    Record {
        current: Some("v1".into()),
        settings: vec![wiring],
        ..Record::default()
    }
    .write(&dir)
    .unwrap();

    crashed_switch(&dir, &settings, false);
    let settled = install::reconcile(&dir).unwrap();
    assert_eq!(settled.current.as_deref(), Some("v1"));
    assert_eq!(settled.pending, None);
}

#[test]
fn a_first_switch_cut_short_is_still_settled() {
    let user = tempfile::tempdir().unwrap();
    let dir = new_install(user.path(), "abcabcabca", &["v2"]);
    let settings = user.path().join("settings.json");
    crashed_switch(&dir, &settings, true);
    let settled = install::reconcile(&dir).unwrap();
    assert_eq!(settled.current.as_deref(), Some("v2"));
    assert_eq!(settled.previous, None);
}

#[test]
fn two_writers_at_once_leave_one_record_and_one_settings_write() {
    let user = tempfile::tempdir().unwrap();
    let dir = new_install(user.path(), "0a0a0a0a0a", &["v1", "v2"]);
    let settings = user.path().join("settings.json");
    let wiring = write_settings(&settings, &dir, "v1", "v1");
    Record {
        current: Some("v1".into()),
        settings: vec![wiring],
        ..Record::default()
    }
    .write(&dir)
    .unwrap();

    let writes = Arc::new(AtomicUsize::new(0));
    let writers: Vec<_> = (0..2)
        .map(|_| {
            let (dir, settings, writes) = (dir.clone(), settings.clone(), writes.clone());
            std::thread::spawn(move || {
                install::switch(&dir, "v2", std::slice::from_ref(&settings), |_| {
                    writes.fetch_add(1, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(100));
                    Ok(vec![write_settings(&settings, &dir, "v2", "v2")])
                })
                .unwrap()
            })
        })
        .collect();
    let mut outcomes: Vec<Switched> = writers.into_iter().map(|w| w.join().unwrap()).collect();
    outcomes.sort_by_key(|o| matches!(o, Switched::Done));
    assert_eq!(outcomes, vec![Switched::AlreadyCurrent, Switched::Done]);
    assert_eq!(writes.load(Ordering::SeqCst), 1);
    let record = Record::read(&dir);
    assert_eq!(record.current.as_deref(), Some("v2"));
    assert_eq!(record.previous.as_deref(), Some("v1"));
    assert_eq!(record.pending, None);
}

/// Lets everyone write to `dir`.
fn open_to_others(dir: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o777)).unwrap();
    }
    #[cfg(windows)]
    {
        let status = std::process::Command::new("icacls")
            .arg(dir)
            .args(["/grant", "*S-1-1-0:(W)"])
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
    }
}

#[test]
fn a_version_folder_others_may_write_to_stops_the_switch() {
    let user = tempfile::tempdir().unwrap();
    let dir = new_install(user.path(), "1b1b1b1b1b", &["v1", "v2"]);
    let target = dir.join(BIN_DIR).join("v2");
    install::check_owner_only(&target).unwrap();
    open_to_others(&target);
    let err = install::check_owner_only(&target).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);

    Record {
        current: Some("v1".into()),
        ..Record::default()
    }
    .write(&dir)
    .unwrap();
    let mut called = false;
    let result = install::switch(&dir, "v2", &[], |_| {
        called = true;
        Ok(Vec::new())
    });
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    assert!(!called, "the settings must not be written");
    let record = Record::read(&dir);
    assert_eq!(record.current.as_deref(), Some("v1"));
    assert_eq!(record.pending, None);
}

#[test]
fn a_record_that_does_not_parse_owns_nothing() {
    let user = tempfile::tempdir().unwrap();
    let dir = new_install(user.path(), "2c2c2c2c2c", &["v1"]);
    fs::write(dir.join(install::record::RECORD_FILE), b"{ not json").unwrap();
    let record = Record::read(&dir);
    assert_eq!(record, Record::default());
    assert!(record.folders_in_use(&dir).is_empty());
    assert!(
        Record::read(&user.path().join("missing"))
            .settings
            .is_empty()
    );
}
