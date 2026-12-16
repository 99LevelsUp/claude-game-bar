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
    write_mixed(file, (install_dir, statusline), (install_dir, hook))
}

/// A settings file whose statusLine runs one install's folder and whose hook runs another's.
fn write_mixed(file: &Path, statusline: (&Path, &str), hook: (&Path, &str)) -> Wiring {
    let tick = format!("{} tick", exe_in(statusline.0, statusline.1).display());
    let stop = format!("{} hook Stop", exe_in(hook.0, hook.1).display());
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
    let removed = install::collect(&a, SystemTime::now()).unwrap();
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
    let lock = install::InstallLock::acquire(&dir, Duration::from_secs(1)).unwrap();
    let removed = install::collect_garbage(&lock, &keep, SystemTime::now()).unwrap();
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
    let plan = wiring_for(settings, dir, "v2");
    let result = install::switch(dir, "v2", &[plan], |_| {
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
    assert_eq!(settled.settings, vec![wiring_for(&settings, &dir, "v2")]);
    assert_eq!(Record::read(&dir), settled);
}

/// The wiring a settings file holds once it runs `folder` for both the status line and the hook.
fn wiring_for(settings: &Path, dir: &Path, folder: &str) -> Wiring {
    let scratch = settings.with_extension("expected.json");
    let wiring = write_settings(&scratch, dir, folder, folder);
    fs::remove_file(&scratch).unwrap();
    Wiring {
        file: settings.to_path_buf(),
        commands: wiring.commands,
    }
}

/// A settings writer that, as the switch contract says, writes only settings that still hold
/// the commands the record says this install wrote.
fn owned_writer(
    settings: PathBuf,
    dir: PathBuf,
    target: &'static str,
) -> impl FnOnce(&Record) -> io::Result<Vec<Wiring>> {
    move |record: &Record| {
        let recorded = &record.settings[0];
        let held = fs::read_to_string(&settings).unwrap_or_default();
        let owned = recorded.commands.is_empty()
            || recorded
                .commands
                .iter()
                .all(|c| held.contains(&serde_json::to_string(c).unwrap()));
        if owned {
            Ok(vec![write_settings(&settings, &dir, target, target)])
        } else {
            Ok(record.settings.clone())
        }
    }
}

#[test]
fn a_switch_after_one_cut_short_settles_it_first_and_still_owns_the_settings() {
    let user = tempfile::tempdir().unwrap();
    let dir = new_install(user.path(), "4e4e4e4e4e", &["v1", "v2", "v3"]);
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
    let outcome = install::switch(
        &dir,
        "v3",
        &[wiring_for(&settings, &dir, "v3")],
        owned_writer(settings.clone(), dir.clone(), "v3"),
    )
    .unwrap();
    assert_eq!(outcome, Switched::Done);
    let record = Record::read(&dir);
    assert_eq!(record.current.as_deref(), Some("v3"));
    assert_eq!(record.previous.as_deref(), Some("v2"));
    assert_eq!(record.settings, vec![wiring_for(&settings, &dir, "v3")]);
}

#[test]
fn settling_keeps_the_recorded_commands_of_a_file_another_install_took_over() {
    let user = tempfile::tempdir().unwrap();
    let dir = new_install(user.path(), "7b7b7b7b7b", &["v1", "v2"]);
    let other = identity::install_dir(user.path(), "8c8c8c8c8c");
    let mine = user.path().join("mine.json");
    let theirs = user.path().join("theirs.json");
    let mine_v1 = write_settings(&mine, &dir, "v1", "v1");
    let theirs_v1 = write_settings(&theirs, &dir, "v1", "v1");
    Record {
        current: Some("v1".into()),
        settings: vec![mine_v1, theirs_v1.clone()],
        ..Record::default()
    }
    .write(&dir)
    .unwrap();

    let plan = [
        wiring_for(&mine, &dir, "v2"),
        wiring_for(&theirs, &dir, "v2"),
    ];
    let result = install::switch(&dir, "v2", &plan, |_| {
        write_settings(&mine, &dir, "v2", "v2");
        write_settings(&theirs, &other, "x1", "x1");
        Err(io::Error::other("the process died here"))
    });
    assert!(result.is_err());
    let settled = install::reconcile(&dir).unwrap();
    assert_eq!(settled.current.as_deref(), Some("v2"));
    assert_eq!(
        settled.settings,
        vec![wiring_for(&mine, &dir, "v2"), theirs_v1]
    );
}

#[test]
fn settling_keeps_the_recorded_commands_of_a_file_another_install_took_over_in_part() {
    let user = tempfile::tempdir().unwrap();
    let dir = new_install(user.path(), "9d9d9d9d9d", &["v1", "v2"]);
    let other = identity::install_dir(user.path(), "0e0e0e0e0e");
    let mine = user.path().join("mine.json");
    let theirs = user.path().join("theirs.json");
    let mine_v1 = write_settings(&mine, &dir, "v1", "v1");
    let theirs_v1 = write_settings(&theirs, &dir, "v1", "v1");
    Record {
        current: Some("v1".into()),
        settings: vec![mine_v1, theirs_v1.clone()],
        ..Record::default()
    }
    .write(&dir)
    .unwrap();

    let plan = [
        wiring_for(&mine, &dir, "v2"),
        wiring_for(&theirs, &dir, "v2"),
    ];
    let result = install::switch(&dir, "v2", &plan, |_| {
        write_settings(&mine, &dir, "v2", "v2");
        // The switch wrote both commands; then another install replaced the status line.
        write_settings(&theirs, &dir, "v2", "v2");
        write_mixed(&theirs, (&other, "x1"), (&dir, "v2"));
        Err(io::Error::other("the process died here"))
    });
    assert!(result.is_err());
    let settled = install::reconcile(&dir).unwrap();
    assert_eq!(settled.current.as_deref(), Some("v2"));
    assert_eq!(
        settled.settings,
        vec![wiring_for(&mine, &dir, "v2"), theirs_v1]
    );
}

#[test]
fn garbage_collection_keeps_a_folder_a_settings_file_still_runs_after_a_partial_takeover() {
    let user = tempfile::tempdir().unwrap();
    let dir = new_install(user.path(), "1f1f1f1f1f", &["v1", "v2"]);
    let other = identity::install_dir(user.path(), "2a2a2a2a2a");
    let theirs = user.path().join("theirs.json");
    let theirs_v1 = write_settings(&theirs, &dir, "v1", "v1");
    Record {
        current: Some("v1".into()),
        settings: vec![theirs_v1],
        ..Record::default()
    }
    .write(&dir)
    .unwrap();

    let plan = [wiring_for(&theirs, &dir, "v2")];
    let result = install::switch(&dir, "v2", &plan, |_| {
        write_mixed(&theirs, (&other, "x1"), (&dir, "v2"));
        Err(io::Error::other("the process died here"))
    });
    assert!(result.is_err());
    let settled = install::reconcile(&dir).unwrap();
    assert_eq!(settled.current.as_deref(), Some("v1"));

    let v2 = dir.join(BIN_DIR).join("v2");
    install::touch_stamp(&v2, SystemTime::now()).unwrap();
    age(&v2.join(folders::STAMP_FILE), 40 * DAY);
    install::collect(&dir, SystemTime::now()).unwrap();
    assert!(v2.exists(), "the hook still runs v2");
}

#[test]
fn a_target_that_is_not_one_folder_name_is_refused() {
    let user = tempfile::tempdir().unwrap();
    let dir = new_install(user.path(), "5f5f5f5f5f", &["v1"]);
    for target in ["..", ".", "", "v1/../..", r"..\x"] {
        let err = install::switch(&dir, target, &[], |_| Ok(Vec::new())).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "{target:?}");
    }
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
    assert_eq!(settled.settings, vec![wiring_for(&settings, &dir, "v2")]);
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

    let plan = wiring_for(&settings, &dir, "v2");
    let writes = Arc::new(AtomicUsize::new(0));
    let writers: Vec<_> = (0..2)
        .map(|_| {
            let (dir, settings, writes, plan) =
                (dir.clone(), settings.clone(), writes.clone(), plan.clone());
            std::thread::spawn(move || {
                install::switch(&dir, "v2", std::slice::from_ref(&plan), |_| {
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

/// A record that exists but cannot be read (here a folder in its place, which fails as a sharing
/// violation would) is an error for every writer and for reconcile, never "no record".
#[test]
fn a_record_that_cannot_be_read_stops_every_writer() {
    let user = tempfile::tempdir().unwrap();
    let dir = new_install(user.path(), "2d2d2d2d2d", &["v1", "v2"]);
    fs::create_dir(dir.join(install::record::RECORD_FILE)).unwrap();
    assert!(Record::try_read(&dir).is_err());
    assert_eq!(Record::read(&dir), Record::default());
    assert!(install::reconcile(&dir).is_err());
    let mut called = false;
    let result = install::switch(&dir, "v2", &[], |_| {
        called = true;
        Ok(Vec::new())
    });
    assert!(result.is_err());
    assert!(!called, "the settings must not be written");
    assert!(install::collect(&dir, SystemTime::now()).is_err());
    // A missing record is still the empty one.
    let fresh = new_install(user.path(), "2e2e2e2e2e", &["v1"]);
    assert_eq!(Record::try_read(&fresh).unwrap(), Record::default());
}

/// Makes `link` a directory link to `target`: a symbolic link on Unix, a junction on Windows
/// (which needs no privilege).
fn link_dir(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
    }
}

#[test]
fn garbage_collection_does_not_follow_a_linked_bin_folder() {
    let user = tempfile::tempdir().unwrap();
    let dir = new_install(user.path(), "6a6a6a6a6a", &[]);
    let outside = user.path().join("outside");
    install::ensure_owner_only(&outside).unwrap();
    let victim = outside.join("old-folder");
    install::ensure_owner_only(&victim).unwrap();
    install::touch_stamp(&victim, SystemTime::now()).unwrap();
    age(&victim.join(folders::STAMP_FILE), 40 * DAY);

    fs::remove_dir(dir.join(BIN_DIR)).unwrap();
    link_dir(&outside, &dir.join(BIN_DIR));
    let err = install::collect(&dir, SystemTime::now()).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    assert!(victim.exists(), "a folder outside the install was removed");
}

/// Replaces the access list of `path` with the one the SDDL string `sddl` describes.
#[cfg(windows)]
fn set_dacl(path: &Path, sddl: &str) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
    use windows_sys::Win32::Security::{
        DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, SetFileSecurityW,
    };

    let sddl: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
    let path: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: both strings are NUL-terminated; `sd` receives a LocalAlloc'd descriptor, freed
    // below.
    unsafe {
        assert_ne!(
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                1,
                &mut sd,
                std::ptr::null_mut()
            ),
            0
        );
        let set = SetFileSecurityW(path.as_ptr(), DACL_SECURITY_INFORMATION, sd);
        LocalFree(sd);
        assert_ne!(set, 0);
    }
}

/// [`set_dacl`] without the assertions, for a drop that may run while a test unwinds.
#[cfg(windows)]
fn try_set_dacl(path: &Path, sddl: &str) {
    let _ = std::panic::catch_unwind(|| set_dacl(path, sddl));
}

/// Gives the owner full access back when dropped, so the temporary folder can be removed even
/// when the test fails.
#[cfg(windows)]
struct OwnerAccessBack<'a>(&'a Path);

#[cfg(windows)]
impl Drop for OwnerAccessBack<'_> {
    fn drop(&mut self) {
        try_set_dacl(self.0, "D:P(A;OICI;FA;;;OW)");
    }
}

/// A conditional allow entry (one the check cannot evaluate) granting everyone full access must
/// fail the owner-only check, as an ordinary allow entry would.
#[cfg(windows)]
#[test]
fn a_conditional_allow_entry_fails_the_owner_only_check() {
    let user = tempfile::tempdir().unwrap();
    let dir = user.path().join("conditional");
    install::ensure_owner_only(&dir).unwrap();
    let _restore = OwnerAccessBack(&dir);
    set_dacl(&dir, "D:P(XA;;FA;;;WD;(Exists Gamebar))");
    let err = install::check_owner_only(&dir).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
}
