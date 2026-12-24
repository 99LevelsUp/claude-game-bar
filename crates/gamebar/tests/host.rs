//! The host over the real machine: its files, the session's environment, the live reads and
//! the clock's offset.

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gamebar::host::LiveHost;
use gamebar_core::host::{DirEntry, FsError, Host};
use serde_json::{Value, json};

fn map(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn host<'s>(base: &[(&str, &str)], session: &[(&str, &str)]) -> LiveHost<'s> {
    LiveHost::new(std::sync::Arc::new(map(base)), map(session))
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as f64
}

#[test]
fn writers_on_several_threads_each_publish_a_whole_file() {
    let tmp = tempfile::tempdir().unwrap();
    let file = s(&tmp.path().join("shared.json"));
    let payloads: Vec<Vec<u8>> = (0..8u8)
        .map(|t| vec![b'a' + t; 1000 + 997 * t as usize])
        .collect();
    std::thread::scope(|scope| {
        for payload in &payloads {
            let file = file.clone();
            scope.spawn(move || {
                let mut h = host(&[], &[]);
                for _ in 0..100 {
                    h.write(&file, payload).expect("every write succeeds");
                }
            });
        }
    });
    let last = std::fs::read(&file).unwrap();
    assert!(payloads.contains(&last), "the file holds one whole payload");
    let names: Vec<String> = std::fs::read_dir(tmp.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["shared.json"]);
}

#[test]
fn a_written_file_reads_back() {
    let tmp = tempfile::tempdir().unwrap();
    let mut h = host(&[], &[]);
    let file = s(&tmp.path().join("a.json"));
    h.write(&file, b"{\"a\":1}").unwrap();
    assert_eq!(h.read(&file).unwrap(), b"{\"a\":1}");
    h.write(&file, b"second").unwrap();
    assert_eq!(h.read_text(&file).unwrap(), "second");
    let st = h.stat(&file).unwrap();
    assert!(!st.is_dir);
    assert_eq!(st.size, 6);
    assert!(
        (st.mtime_ms - now_ms()).abs() < 60_000.0,
        "mtime {} is ms since the epoch",
        st.mtime_ms
    );
    // Nothing but the file is left: the temporary file was renamed over it.
    let names: Vec<String> = h
        .read_dir(&s(tmp.path()))
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(names, ["a.json"]);
    // A write does not make the folder it writes into.
    let deep = s(&tmp.path().join("no").join("such.json"));
    assert_eq!(h.write(&deep, b"x"), Err(FsError::NotFound));
}

#[test]
fn a_missing_file_is_not_found() {
    let tmp = tempfile::tempdir().unwrap();
    let mut h = host(&[], &[]);
    let file = s(&tmp.path().join("missing.json"));
    assert_eq!(h.read(&file), Err(FsError::NotFound));
    assert_eq!(h.stat(&file), Err(FsError::NotFound));
    assert_eq!(h.remove(&file), Err(FsError::NotFound));
    assert_eq!(h.read_dir(&file), Err(FsError::NotFound));
    assert!(!h.exists(&file));
}

#[test]
fn a_folder_lists_its_files_and_folders() {
    let tmp = tempfile::tempdir().unwrap();
    let mut h = host(&[], &[]);
    let dir = s(tmp.path());
    h.write(&s(&tmp.path().join("a.txt")), b"a").unwrap();
    h.mkdir_all(&s(&tmp.path().join("sub"))).unwrap();
    let mut list = h.read_dir(&dir).unwrap();
    list.sort_by(|a, b| a.name.cmp(&b.name));
    assert_eq!(
        list,
        [
            DirEntry {
                name: "a.txt".into(),
                is_dir: false
            },
            DirEntry {
                name: "sub".into(),
                is_dir: true
            },
        ]
    );
    assert!(h.stat(&s(&tmp.path().join("sub"))).unwrap().is_dir);
}

#[test]
fn a_rename_moves_and_a_remove_deletes() {
    let tmp = tempfile::tempdir().unwrap();
    let mut h = host(&[], &[]);
    let (from, to) = (s(&tmp.path().join("from")), s(&tmp.path().join("to")));
    h.write(&from, b"moved").unwrap();
    h.write(&to, b"replaced").unwrap();
    h.rename(&from, &to).unwrap();
    assert_eq!(h.read(&from), Err(FsError::NotFound));
    assert_eq!(h.read_text(&to).unwrap(), "moved");
    h.remove(&to).unwrap();
    assert!(!h.exists(&to));
}

#[test]
fn mkdir_all_makes_the_missing_parents() {
    let tmp = tempfile::tempdir().unwrap();
    let mut h = host(&[], &[]);
    let deep = tmp.path().join("a").join("b").join("c");
    h.mkdir_all(&s(&deep)).unwrap();
    assert!(h.stat(&s(&deep)).unwrap().is_dir);
    // Again is fine.
    h.mkdir_all(&s(&deep)).unwrap();
}

#[test]
fn the_session_env_is_the_base_with_the_forwarded_names_replaced() {
    let h = host(
        &[
            ("GAMEBAR_SKIN", "doom"),
            ("GAMEBAR_GLYPHS", "octant"),
            ("GAMEBAR_USER_DIR", "/base/user"),
            ("PATH", "/bin"),
        ],
        &[("GAMEBAR_SKIN", "minecraft")],
    );
    // A forwarded name the session sets wins over the base.
    assert_eq!(h.env("GAMEBAR_SKIN").as_deref(), Some("minecraft"));
    // A forwarded name the session leaves unset is unset, whatever the base has.
    assert_eq!(h.env("GAMEBAR_GLYPHS"), None);
    // Any other name comes from the base.
    assert_eq!(h.env("GAMEBAR_USER_DIR").as_deref(), Some("/base/user"));
    assert_eq!(h.env("PATH").as_deref(), Some("/bin"));
    assert_eq!(h.env("NOT_SET"), None);
}

#[test]
fn the_home_and_runtime_directories_come_from_the_host_env() {
    let home_key = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let h = host(&[(home_key, "/the/home")], &[]);
    assert_eq!(h.home_dir(), "/the/home");
    assert_eq!(host(&[], &[]).home_dir(), "");
    #[cfg(unix)]
    {
        let tmp = tempfile::tempdir().unwrap();
        let xdg = s(tmp.path());
        let mut h = host(&[("XDG_RUNTIME_DIR", xdg.as_str())], &[]);
        assert_eq!(
            h.default_runtime_dir(),
            s(&tmp.path().join("gamebar")),
            "an XDG_RUNTIME_DIR this user owns"
        );
    }
    #[cfg(windows)]
    {
        let mut h = host(&[], &[]);
        let dir = h.default_runtime_dir();
        let temp = std::env::temp_dir();
        assert_eq!(Path::new(&dir), temp.as_path(), "the temp directory");
        assert!(
            !dir.ends_with('\\'),
            "no trailing separator, as os.tmpdir()"
        );
    }
}

#[test]
fn the_wall_clock_is_now() {
    let mut h = host(&[], &[]);
    let wall = h.live("clock.wall", &Value::Null).unwrap();
    let wall = wall.as_f64().expect("a number");
    assert!((wall - now_ms()).abs() < 1000.0, "{wall}");
    assert_eq!(wall.fract(), 0.0, "whole milliseconds, as Date.now()");
}

#[test]
fn the_clock_is_the_local_time_of_day() {
    let mut h = host(&[], &[]);
    let now = now_ms() / 1000.0;
    let clock = h.live("sys.clock", &json!(now)).unwrap();
    let clock = clock.as_f64().expect("a number");
    assert!((0.0..86400.0).contains(&clock), "{clock}");
    assert_eq!(clock.fract(), 0.0);
    // Worked out apart from the offset, the two must agree.
    let offset = h.utc_offset();
    let expect = (now.floor() as i64 + offset).rem_euclid(86400);
    assert_eq!(clock as i64, expect, "offset {offset}");
    assert!(h.live("sys.clock", &Value::Null).is_err());
}

#[test]
fn the_offset_is_a_real_time_zone() {
    let h = host(&[], &[]);
    let offset = h.utc_offset();
    assert!((-14 * 3600..=14 * 3600).contains(&offset), "{offset}");
    #[cfg(unix)]
    {
        let out = std::process::Command::new("date").arg("+%z").output().ok();
        if let Some(out) = out.filter(|o| o.status.success()) {
            let z = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let sign = if z.starts_with('-') { -1 } else { 1 };
            let digits = &z[1..];
            let hours: i64 = digits[..2].parse().unwrap();
            let mins: i64 = digits[2..4].parse().unwrap();
            assert_eq!(
                offset,
                sign * (hours * 3600 + mins * 60),
                "date +%z says {z}"
            );
        }
    }
}

#[test]
fn memory_has_free_within_total() {
    let mut h = host(&[], &[]);
    let ram = h.live("sys.ram", &Value::Null).unwrap();
    let (free, total) = (
        ram["free"].as_f64().unwrap(),
        ram["total"].as_f64().unwrap(),
    );
    assert!(0.0 < free && free <= total, "free {free}, total {total}");
    assert!(total > 64.0 * 1024.0 * 1024.0, "bytes, not kB: {total}");
}

fn cpu(h: &mut LiveHost) -> Vec<(f64, f64)> {
    let v = h.live("sys.cpu", &Value::Null).unwrap();
    v.as_array()
        .expect("an array")
        .iter()
        .map(|c| (c["total"].as_f64().unwrap(), c["idle"].as_f64().unwrap()))
        .collect()
}

#[test]
fn each_core_has_its_times() {
    let mut h = host(&[], &[]);
    let started = Instant::now();
    let before = cpu(&mut h);
    assert!(!before.is_empty());
    for (total, idle) in &before {
        assert!(
            *total >= *idle && *idle >= 0.0,
            "total {total}, idle {idle}"
        );
    }
    // Each core's total is all of its time, so it grows with the wall clock, one millisecond per
    // millisecond, however busy the machine is. A total that counted the idle time twice would
    // grow by the idle time more. Linux leaves out iowait, softirq and the time that a virtual
    // machine is not given, on a busy host more than half of it, so there it only has to grow.
    std::thread::sleep(Duration::from_millis(1000));
    let after = cpu(&mut h);
    let elapsed = started.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(after.len(), before.len());
    let grown: f64 = after.iter().zip(&before).map(|(a, b)| a.0 - b.0).sum();
    let per_core = grown / before.len() as f64;
    let least = if cfg!(target_os = "linux") {
        0.0
    } else {
        0.5 * elapsed
    };
    assert!(
        least < per_core && per_core < 1.25 * elapsed,
        "each core's total grew {per_core} ms in {elapsed} ms"
    );
}

#[test]
fn a_disk_has_free_blocks_within_its_blocks() {
    let tmp = tempfile::tempdir().unwrap();
    let mut h = host(&[], &[]);
    for arg in [json!(s(tmp.path())), Value::Null] {
        let d = h.live("sys.disk", &arg).unwrap();
        let (blocks, bfree) = (d["blocks"].as_f64().unwrap(), d["bfree"].as_f64().unwrap());
        assert!(
            blocks >= bfree && bfree > 0.0,
            "blocks {blocks}, bfree {bfree}"
        );
    }
    let missing = s(&tmp.path().join("no-such-dir"));
    assert!(h.live("sys.disk", &json!(missing)).is_err());
}

#[test]
fn an_unknown_read_fails() {
    let mut h = host(&[], &[]);
    let e = h.live("sys.nope", &Value::Null).unwrap_err();
    assert!(e.contains("sys.nope"), "{e}");
    assert!(h.replayed("sys.ram").is_none());
}

#[test]
fn a_files_tail_is_its_last_bytes_and_no_more() {
    let dir = tempfile::tempdir().unwrap();
    let file = s(&dir.path().join("t"));
    std::fs::write(&file, "0123456789").unwrap();
    let mut host = host(&[], &[]);
    assert_eq!(host.read_tail(&file, 4).unwrap(), b"6789");
    assert_eq!(host.read_tail(&file, 10).unwrap(), b"0123456789");
    assert_eq!(host.read_tail(&file, 99).unwrap(), b"0123456789");
    assert_eq!(
        host.read_tail(&format!("{file}x"), 4),
        Err(FsError::NotFound)
    );
}
