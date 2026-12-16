//! The host over the real machine: its files, the session's environment, the live reads, the
//! clock's offset, and a whole render drawn through it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gamebar::host::{AssetInstall, FORWARDED_ENV, LiveHost, ScriptHost};
use gamebar_core::host::{DirEntry, FsError, Host};
use gamebar_core::js::{Obj, Value, json_parse};
use gamebar_core::render::{RenderOptions, ScriptState, Scripts, WarningStore, render_session};
use gamebar_core::skin::scripts::PASS_BUDGET_MS;

/// The repository root: the package root the games are read from.
fn repo_root() -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let p = std::fs::canonicalize(p).expect("the repository root");
    let s = p.to_string_lossy().to_string();
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
}

fn map(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn host<'s>(base: &[(&str, &str)], session: &[(&str, &str)]) -> LiveHost<'s> {
    LiveHost::new(&repo_root(), std::sync::Arc::new(map(base)), map(session))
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
    // Like Node's writeFileSync, a write does not make the folder it writes into.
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
            ("COLUMNS", "80"),
            ("GAMEBAR_SKIN", "doom"),
            ("DOOMBAR_SKIN", "doom-line"),
            ("MUGSHOT_STATE", "/base/state.json"),
            ("GAMEBAR_USER_DIR", "/base/user"),
            ("PATH", "/bin"),
        ],
        &[("COLUMNS", "120"), ("DOOMBAR_SKIN", "minecraft")],
    );
    // A forwarded name the session sets wins over the base.
    assert_eq!(h.env("COLUMNS").as_deref(), Some("120"));
    assert_eq!(h.env("DOOMBAR_SKIN").as_deref(), Some("minecraft"));
    // A forwarded name the session leaves unset is unset, whatever the base has: a session that
    // sets only the old name is never overruled by a new name the base inherited.
    assert_eq!(h.env("GAMEBAR_SKIN"), None);
    assert_eq!(h.env("MUGSHOT_STATE"), None);
    // Any other name comes from the base.
    assert_eq!(h.env("GAMEBAR_USER_DIR").as_deref(), Some("/base/user"));
    assert_eq!(h.env("PATH").as_deref(), Some("/bin"));
    assert_eq!(h.env("NOT_SET"), None);
    assert!(FORWARDED_ENV.contains(&"COLUMNS"));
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
    let wall = h.live("clock.wall", &Value::Undefined).unwrap();
    let wall = wall.as_num().expect("a number");
    assert!((wall - now_ms()).abs() < 1000.0, "{wall}");
    assert_eq!(wall.fract(), 0.0, "whole milliseconds, as Date.now()");
}

#[test]
fn the_clock_is_the_local_time_of_day() {
    let mut h = host(&[], &[]);
    let now = now_ms() / 1000.0;
    let clock = h.live("sys.clock", &Value::Num(now)).unwrap();
    let clock = clock.as_num().expect("a number");
    assert!((0.0..86400.0).contains(&clock), "{clock}");
    assert_eq!(clock.fract(), 0.0);
    // Worked out apart from the offset, the two must agree.
    let offset = h.utc_offset();
    let expect = (now.floor() as i64 + offset).rem_euclid(86400);
    assert_eq!(clock as i64, expect, "offset {offset}");
    assert!(h.live("sys.clock", &Value::Undefined).is_err());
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
    let ram = h.live("sys.ram", &Value::Undefined).unwrap();
    let (free, total) = (
        ram.get("free").as_num().unwrap(),
        ram.get("total").as_num().unwrap(),
    );
    assert!(0.0 < free && free <= total, "free {free}, total {total}");
    assert!(total > 64.0 * 1024.0 * 1024.0, "bytes, not kB: {total}");
}

fn cpu(h: &mut LiveHost) -> Vec<(f64, f64)> {
    let v = h.live("sys.cpu", &Value::Undefined).unwrap();
    v.as_arr()
        .expect("an array")
        .iter()
        .map(|c| {
            (
                c.get("total").as_num().unwrap(),
                c.get("idle").as_num().unwrap(),
            )
        })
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
    // grow by the idle time more. The low bound leaves room for the time Node leaves out on Linux
    // (iowait, softirq, steal on a virtual machine).
    std::thread::sleep(Duration::from_millis(1000));
    let after = cpu(&mut h);
    let elapsed = started.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(after.len(), before.len());
    let grown: f64 = after.iter().zip(&before).map(|(a, b)| a.0 - b.0).sum();
    let per_core = grown / before.len() as f64;
    assert!(
        (0.5 * elapsed..1.25 * elapsed).contains(&per_core),
        "each core's total grew {per_core} ms in {elapsed} ms"
    );
}

#[test]
fn a_disk_has_free_blocks_within_its_blocks() {
    let tmp = tempfile::tempdir().unwrap();
    let mut h = host(&[], &[]);
    for arg in [Value::str(s(tmp.path())), Value::Undefined] {
        let d = h.live("sys.disk", &arg).unwrap();
        let (blocks, bfree) = (
            d.get("blocks").as_num().unwrap(),
            d.get("bfree").as_num().unwrap(),
        );
        assert!(
            blocks >= bfree && bfree > 0.0,
            "blocks {blocks}, bfree {bfree}"
        );
    }
    let missing = s(&tmp.path().join("no-such-dir"));
    assert!(h.live("sys.disk", &Value::str(missing)).is_err());
}

#[test]
fn the_usage_hash_is_the_install_id() {
    let mut h = host(&[], &[]);
    let v = h.live("assets.usage", &Value::Undefined).unwrap();
    assert_eq!(v.as_str(), Some(gamebar::identity::current().id.as_str()));
}

#[test]
fn an_install_is_queued_not_run() {
    let mut h = host(&[], &[]);
    let args =
        gamebar_core::obj! { "game" => "doom", "dir" => "/games/doom", "key" => "doom@1.2.3" };
    let v = h.live("assets.install", &args).unwrap();
    assert!(matches!(v, Value::Undefined));
    assert_eq!(
        h.take_installs(),
        [AssetInstall {
            game: "doom".into(),
            dir: "/games/doom".into(),
            key: "doom@1.2.3".into(),
        }]
    );
    assert!(h.take_installs().is_empty(), "drained");
}

#[test]
fn an_unknown_read_fails() {
    let mut h = host(&[], &[]);
    let e = h.live("sys.nope", &Value::Undefined).unwrap_err();
    assert!(e.contains("sys.nope"), "{e}");
    assert!(h.replayed("sys.ram").is_none());
}

#[test]
fn the_pass_counts_the_time_batches_take() {
    // Without a script host the pass has no time.
    let mut bare = host(&[], &[]);
    assert_eq!(
        bare.live("scripts.left", &Value::Undefined)
            .unwrap()
            .as_num(),
        Some(0.0)
    );
    let batch = gamebar_core::obj! { "calls" => Value::Arr(vec![]), "deadlineMs" => 100.0 };
    assert!(bare.live("scripts.run", &batch).is_err());

    let mut scripts = ScriptHost::new();
    {
        let mut h = host(&[], &[]).with_scripts(&mut scripts);
        assert_eq!(
            h.live("scripts.left", &Value::Undefined).unwrap().as_num(),
            Some(PASS_BUDGET_MS)
        );
        let results = h.live("scripts.run", &batch).unwrap();
        assert_eq!(results.as_arr().map(Vec::len), Some(0));
        let left = h.live("scripts.left", &Value::Undefined).unwrap();
        assert!(left.as_num().unwrap() <= PASS_BUDGET_MS);
    }
    scripts.start_pass();
    assert_eq!(scripts.left_ms(), PASS_BUDGET_MS);
    // A batch that fails still hands the script host back: the next batch runs.
    {
        let mut h = host(&[], &[]).with_scripts(&mut scripts);
        let broken = gamebar_core::obj! { "calls" => "not a list", "deadlineMs" => 100.0 };
        let _ = h.live("scripts.run", &broken);
        let again = h.live("scripts.run", &batch).unwrap();
        assert_eq!(again.as_arr().map(Vec::len), Some(0));
    }
}

#[test]
fn a_session_renders_through_the_host() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = |name: &str| {
        let p = tmp.path().join(name);
        std::fs::create_dir_all(&p).unwrap();
        s(&p)
    };
    let (runtime, user, home, work) = (dir("runtime"), dir("user"), dir("home"), dir("work"));
    let base = [
        ("GAMEBAR_RUNTIME_DIR", runtime.as_str()),
        ("GAMEBAR_USER_DIR", user.as_str()),
        ("HOME", home.as_str()),
        ("USERPROFILE", home.as_str()),
        ("GAMEBAR_INERT", "1"),
        // Forwarded names in the base are dropped: the session's own count.
        ("COLUMNS", "40"),
    ];
    let session = [("COLUMNS", "100"), ("GAMEBAR_SKIN", "doom")];
    let transcript = s(&PathBuf::from(&work).join("session.jsonl"));
    let payload = json_parse(&format!(
        r#"{{
            "session_id": "smoke",
            "cwd": {work},
            "workspace": {{ "current_dir": {work} }},
            "model": {{ "display_name": "Opus" }},
            "context_window": {{ "used_percentage": 61.4, "context_window_size": 1000000 }},
            "rate_limits": {{
                "five_hour": {{ "used_percentage": 47, "resets_at": {five} }},
                "seven_day": {{ "used_percentage": 22, "resets_at": {seven} }}
            }},
            "cost": {{ "total_cost_usd": 3.27, "total_duration_ms": 5432000 }},
            "transcript_path": {transcript}
        }}"#,
        work = serde_json::to_string(&work).unwrap(),
        transcript = serde_json::to_string(&transcript).unwrap(),
        five = (now_ms() / 1000.0) as i64 + 3600,
        seven = (now_ms() / 1000.0) as i64 + 86400,
    ))
    .expect("the payload parses");

    let mut scripts = ScriptHost::new();
    let mut state = ScriptState::default();
    let mut store = Obj::new();
    let lines = {
        let mut h = host(&base, &session).with_scripts(&mut scripts);
        let lines = render_session(
            &mut h,
            RenderOptions {
                data: payload,
                now: now_ms() / 1000.0,
                blank: false,
                session: None,
                warning_store: WarningStore::Memory(&mut store),
                scripts: Scripts::Kept(&mut state),
            },
        )
        .expect("the session renders");
        assert!(h.take_installs().is_empty(), "the checkout has the assets");
        lines
    };
    let text: Vec<String> = lines
        .iter()
        .map(|l| gamebar_core::text::strip_ansi(l))
        .collect();
    assert!(
        text.iter().any(|l| !l.trim().is_empty()),
        "{}",
        text.join("\n")
    );
    assert!(
        text.iter().all(|l| !l.contains("cannot be drawn")),
        "{}",
        text.join("\n")
    );
    // The DOOM mugshot's script ran in the shared pass.
    assert!(
        scripts.left_ms() < PASS_BUDGET_MS,
        "the scripts took no time from the pass"
    );
    assert!(!state.0.is_empty(), "the session's script state is kept");
}
