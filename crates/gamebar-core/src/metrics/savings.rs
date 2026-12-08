//! Token-savings values, read from what context-optimisation tools already keep on disk. No plugin
//! patching, no binary spawn. The paths can be overridden (`GAMEBAR_*`) for tests.

use crate::dirs::{read_learned, session_paths, sid_key};
use crate::host::{Host, env_get, observe};
use crate::js::{Obj, Value, json_parse, json_stringify};
use crate::path::Platform;

use super::ops::{js_add, or, spread};

fn events_path<H: Host + ?Sized>(host: &H) -> String {
    match env_get(host, "EVENTS").filter(|s| !s.is_empty()) {
        Some(p) => p,
        None => host
            .paths()
            .join(&[&host.home_dir(), ".lean-ctx", "events.jsonl"]),
    }
}

fn llmlingua_path<H: Host + ?Sized>(host: &H) -> String {
    match env_get(host, "LLMLINGUA").filter(|s| !s.is_empty()) {
        Some(p) => p,
        None => host
            .paths()
            .join(&[&host.home_dir(), ".llmlingua-stats.json"]),
    }
}

/// A missing file or malformed JSON is null (the value simply never appears).
fn read_json<H: Host + ?Sized>(host: &mut H, p: &str) -> Value {
    match host.read_text(p).ok().map(|t| json_parse(&t)) {
        Some(Ok(v)) => v,
        _ => Value::Null,
    }
}

/// Windows file systems ignore case, POSIX ones do not: case is folded only on Windows, so
/// `/home/User` and `/home/user` stay apart elsewhere.
fn norm_path<H: Host + ?Sized>(host: &H, p: &Value) -> String {
    let s = p.to_js_string().replace('\\', "/");
    if host.platform() == Platform::Win32 {
        s.to_lowercase()
    } else {
        s
    }
}

/// The session's lean-ctx savings: the tokens saved, and the share of the original tokens saved
/// (null before any original is known), from the totals accumulated over the session.
fn lean_result(st: &Obj) -> Value {
    let saved = st.at("saved");
    let original = st.at("original").to_number();
    let mut o = Obj::new();
    o.set("count", saved.clone());
    o.set(
        "share",
        if original > 0.0 {
            Value::Num((100.0 * saved.to_number()) / original)
        } else {
            Value::Null
        },
    );
    Value::Obj(o)
}

/// The lean-ctx log `events` read past `offset`: `{ size: -1 }` when there is no log, else its
/// size, and the offset and the saved and original totals once the complete lines past `offset`
/// whose path is under `cwd_n` are added to `saved` and `original`.
fn read_events<H: Host + ?Sized>(
    host: &mut H,
    events: &str,
    offset: &Value,
    saved: &Value,
    original: &Value,
    cwd_n: &str,
) -> Value {
    let size = match host.stat(events) {
        Ok(s) => s.size as f64,
        Err(_) => -1.0, // no log
    };
    let mut out = Obj::new();
    out.set("size", Value::Num(size));
    if size < 0.0 {
        return Value::Obj(out);
    }
    // First sight of this session: count from now on.
    let mut offset = if matches!(offset, Value::Null) {
        Value::Num(size)
    } else {
        offset.clone()
    };
    // A log that shrank was rotated by lean-ctx (old events go to its archives, the restarted log
    // holds only new ones): the running total stays and the log is read again from 0.
    if offset.to_number() > size {
        offset = Value::Num(0.0);
    }
    let mut saved = saved.clone();
    let mut original = original.clone();
    let from = offset.to_number();
    if size > from {
        let chunk = match host.read(events) {
            Ok(bytes) => {
                let end = (size as usize).min(bytes.len());
                let start = (from.max(0.0) as usize).min(end);
                String::from_utf8_lossy(&bytes[start..end]).into_owned()
            }
            Err(_) => String::new(),
        };
        // Complete lines only; a partial tail waits for its newline.
        if let Some(last_nl) = chunk.rfind('\n') {
            for ln in chunk[..last_nl].split('\n') {
                if ln.is_empty() {
                    continue;
                }
                let Ok(o) = json_parse(ln) else { continue };
                let ev = o.get("kind");
                if !ev.truthy()
                    || ev.get("type").as_str() != Some("ToolCall")
                    || !ev.get("path").truthy()
                {
                    continue;
                }
                // cwd_n ends in "/", so the match is on a path boundary.
                if !norm_path(host, ev.get("path")).starts_with(cwd_n) {
                    continue;
                }
                saved = js_add(&saved, &or(ev.get("tokens_saved"), Value::Num(0.0)));
                original = js_add(&original, &or(ev.get("tokens_original"), Value::Num(0.0)));
            }
            offset = js_add(&offset, &Value::Num(chunk[..=last_nl].len() as f64));
        }
    }
    out.set("offset", offset);
    out.set("saved", saved);
    out.set("original", original);
    Value::Obj(out)
}

/// The session's lean-ctx savings. lean-ctx's own live file is one global file every session
/// overwrites, so it cannot be per session; its events log is append-only and each ToolCall carries
/// the path it compressed, so the bar sums `tokens_saved` over the new events (tracked by byte
/// offset) whose path is under the current cwd, accumulated in a per-session file. The total
/// follows cwd changes and reads only the bytes appended since the last render. Two sessions in the
/// same project at once both count the same events: that cannot be split from disk.
fn lean_ctx_savings<H: Host + ?Sized>(
    host: &mut H,
    cwd: &Value,
    sid: &str,
) -> Result<Value, String> {
    if !cwd.truthy() {
        return Ok(Value::Null);
    }
    // Match on a path boundary, not a prefix.
    let cwd_n = format!("{}/", norm_path(host, cwd).trim_end_matches('/'));
    let sp = match env_get(host, "SAVINGS_STATE").filter(|s| !s.is_empty()) {
        Some(set) => set,
        None => session_paths(host, &Value::str(sid)).savings,
    };
    let events = events_path(host);
    let mut st = Obj::new();
    st.set("offset", Value::Null);
    st.set("saved", Value::Num(0.0));
    st.set("original", Value::Num(0.0));
    // (The pre-1.0.0 place of this file is not read in 4.0.)
    if let Some(Ok(parsed)) = read_learned(host, &sp).map(|t| json_parse(&t))
        && !matches!(parsed, Value::Null)
    {
        for (k, v) in spread(&parsed).entries() {
            st.set(k.clone(), v.clone());
        }
    }
    let before = json_stringify(&Value::Obj(st.clone()), "");

    // The log is lean-ctx's, outside the bar's directories: a recorded render keeps only the sums.
    let (offset, saved, original) = (
        st.at("offset").clone(),
        st.at("saved").clone(),
        st.at("original").clone(),
    );
    let log = observe(host, "savings.leanctx", |h| {
        Ok(read_events(h, &events, &offset, &saved, &original, &cwd_n))
    })?;
    if log.get("size").to_number() < 0.0 {
        // the log is gone: the total so far stands
        return Ok(if st.at("saved").to_number() > 0.0 {
            lean_result(&st)
        } else {
            Value::Null
        });
    }
    st.set("offset", log.get("offset").clone());
    st.set("saved", log.get("saved").clone());
    st.set("original", log.get("original").clone());
    let after = json_stringify(&Value::Obj(st.clone()), "");
    if after != before
        && let Some(text) = after
    {
        let _ = host.write(&sp, text.as_bytes());
    }
    Ok(if st.at("saved").to_number() > 0.0 {
        lean_result(&st)
    } else {
        Value::Null
    })
}

/// The session's llmlingua savings. smart-read keys its sessions by `CLAUDE_CODE_SESSION_ID`, the
/// same id the bar gets, so `sessions[sid]` is read; a writer that keeps only lifetime totals names
/// no session and shows nothing. The tokens saved, and the share saved: `last_saved_pct`, or from
/// the ratio when that is all there is (a ratio of r keeps 1/r of the original, so 1 - 1/r of it
/// was saved).
fn lingua_savings<H: Host + ?Sized>(host: &mut H, sid: &str) -> Value {
    let p = llmlingua_path(host);
    let d = read_json(host, &p);
    let sessions = if d.truthy() { d.get("sessions") } else { &d };
    let s = if sessions.truthy() {
        sessions.get(sid)
    } else {
        sessions
    };
    let saved_some = s.get("tokens_saved").to_number() > 0.0;
    if !s.truthy() || !saved_some {
        return Value::Null;
    }
    let count = s.get("tokens_saved").clone();
    let ratio = s.get("last_ratio").to_number();
    let share = if !s.get("last_saved_pct").is_nullish() {
        Value::Num(s.get("last_saved_pct").to_number())
    } else if !s.get("last_ratio").is_nullish() && ratio > 0.0 {
        Value::Num(100.0 * (1.0 - 1.0 / ratio))
    } else {
        Value::Null
    };
    let mut o = Obj::new();
    o.set("count", count);
    o.set("share", share);
    Value::Obj(o)
}

/// The savings values of the session.
pub fn stats_values<H: Host + ?Sized>(
    host: &mut H,
    data: &Value,
    cwd: &Value,
) -> Result<Obj, String> {
    let mut v = Obj::new();
    let raw_sid = if data.truthy() && data.get("session_id").truthy() {
        data.get("session_id").to_js_string()
    } else {
        "default".to_string()
    };
    // the file-system-safe state-file key
    let sid = sid_key(&Value::Str(raw_sid.clone()));
    let lean = lean_ctx_savings(host, cwd, &sid)?;
    if lean.truthy() {
        v.set("save.leanctx", lean.get("count").clone());
        if !matches!(lean.get("share"), Value::Null) {
            v.set("save.leanctx.share", lean.get("share").clone());
        }
    }
    // smart-read keys its sessions by the raw id, so the unsanitised one is looked up. The stats
    // file is smart-read's, outside the bar's directories: a recorded render keeps only this.
    let ling = observe(host, "savings.lingua", |h| Ok(lingua_savings(h, &raw_sid)))?;
    if ling.truthy() {
        v.set("save.lingua", ling.get("count").clone());
        if !matches!(ling.get("share"), Value::Null) {
            v.set("save.lingua.share", ling.get("share").clone());
        }
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::js::math_round;
    use crate::metrics::format::format_value;
    use crate::metrics::testhost::MemHost;
    use crate::obj;

    const CWD: &str = "D:/Smeti/Dev/Claude/proj";
    const MISSING: &str = "/sb/does-not-exist";

    /// What the bar says of a saving: the tokens, and the share when it is known ("8.3k 63%").
    fn said(v: &Obj, k: &str) -> Option<String> {
        if !v.has(k) {
            return None;
        }
        let mut s = format_value("count", v.at(k), false);
        let share = format!("{k}.share");
        if v.has(&share) {
            s += &format!(
                " {}%",
                crate::js::num_to_string(math_round(v.at(&share).to_number()))
            );
        }
        Some(s)
    }

    /// A ToolCall event line; `p` None for a path-less event (ctx_shell).
    fn tc(saved: f64, orig: f64, p: Option<&str>) -> String {
        let mut kind = Obj::new();
        kind.set("type", Value::str("ToolCall"));
        kind.set("tool", Value::str("ctx_read"));
        kind.set("tokens_saved", Value::Num(saved));
        kind.set("tokens_original", Value::Num(orig));
        if let Some(p) = p {
            kind.set("path", Value::str(p));
        }
        json_stringify(&obj! { "id" => 1.0, "kind" => Value::Obj(kind) }, "").unwrap() + "\n"
    }

    struct Scenario {
        h: MemHost,
        events: String,
    }

    impl Scenario {
        fn new(seq: u32) -> Scenario {
            let mut h = MemHost::new();
            let events = format!("/sb/events-{seq}.jsonl");
            h.set_env("GAMEBAR_EVENTS", &events);
            h.set_env("GAMEBAR_SAVINGS_STATE", &format!("/sb/state-{seq}.json"));
            h.set_env("GAMEBAR_LLMLINGUA", MISSING);
            Scenario { h, events }
        }
        fn stats(&mut self, cwd: &str) -> Obj {
            let cwd = Value::str(cwd);
            stats_values(&mut self.h, &obj! { "session_id" => "test" }, &cwd).unwrap()
        }
        fn append(&mut self, text: &str) {
            let events = self.events.clone();
            self.h.append(&events, text);
        }
    }

    #[test]
    fn lean_ctx_savings_count_from_the_session_on() {
        // The first sight starts at the log's end: older events are not counted.
        let mut s = Scenario::new(0);
        s.append(&tc(999.0, 1000.0, Some(&format!("{CWD}/old.js"))));
        assert!(!s.stats(CWD).has("save.leanctx"));
        // New events under the cwd are summed; the share comes from the totals.
        s.append(&tc(800.0, 1000.0, Some(&format!("{CWD}/a.js"))));
        let v = s.stats(CWD);
        assert_eq!(said(&v, "save.leanctx").as_deref(), Some("800 80%"));
        assert_eq!(v.at("save.leanctx.share").as_num(), Some(80.0));
    }

    #[test]
    fn only_events_under_the_cwd_count() {
        let mut s = Scenario::new(1);
        s.append("");
        s.stats(CWD);
        s.append(&tc(800.0, 1000.0, Some(&format!("{CWD}/a.js"))));
        s.append(&tc(5000.0, 6000.0, Some("D:/Karat/other/b.cs")));
        s.append(&tc(300.0, 400.0, None));
        assert_eq!(
            said(&s.stats(CWD), "save.leanctx").as_deref(),
            Some("800 80%")
        );
        // A sibling directory sharing the prefix does not count.
        let mut s = Scenario::new(2);
        s.append("");
        s.stats(CWD);
        s.append(&tc(700.0, 1000.0, Some(&format!("{CWD}-sibling/x.js"))));
        assert!(!s.stats(CWD).has("save.leanctx"));
    }

    #[test]
    fn the_total_follows_a_cwd_change() {
        let mut s = Scenario::new(3);
        s.append("");
        s.stats(CWD);
        s.append(&tc(800.0, 1000.0, Some(&format!("{CWD}/a.js"))));
        assert_eq!(
            said(&s.stats(CWD), "save.leanctx").as_deref(),
            Some("800 80%")
        );
        let cwd2 = "D:/Karat/other";
        s.append(&tc(1200.0, 2000.0, Some(&format!("{cwd2}/c.cs"))));
        assert_eq!(
            said(&s.stats(cwd2), "save.leanctx").as_deref(),
            Some("2.0k 67%")
        );
    }

    #[test]
    fn a_partial_line_waits_for_its_newline() {
        let mut s = Scenario::new(4);
        s.append("");
        s.stats(CWD);
        s.append(&tc(1000.0, 2000.0, Some(&format!("{CWD}/a.js"))));
        assert_eq!(
            said(&s.stats(CWD), "save.leanctx").as_deref(),
            Some("1.0k 50%")
        );
        let kind = obj! {
            "type" => "ToolCall",
            "path" => format!("{CWD}/b.js"),
            "tokens_saved" => 500.0,
            "tokens_original" => 500.0,
        };
        s.append(&json_stringify(&obj! { "id" => 2.0, "kind" => kind }, "").unwrap());
        assert_eq!(
            said(&s.stats(CWD), "save.leanctx").as_deref(),
            Some("1.0k 50%")
        );
        s.append("\n");
        assert_eq!(
            said(&s.stats(CWD), "save.leanctx").as_deref(),
            Some("1.5k 60%")
        );
    }

    #[test]
    fn a_rotated_log_and_the_count_format() {
        let mut s = Scenario::new(5);
        s.append(
            &(tc(800.0, 1000.0, Some(&format!("{CWD}/a.js")))
                + &tc(800.0, 1000.0, Some(&format!("{CWD}/b.js")))),
        );
        s.h.put(
            "/sb/state-5.json",
            r#"{"offset":999999,"saved":1234,"original":2000}"#,
        );
        // The offset past the log's end means a rotation: the total stays and the log is read from 0.
        assert_eq!(
            s.stats(CWD).at("save.leanctx").as_num(),
            Some(1234.0 + 1600.0)
        );

        let mut s = Scenario::new(6);
        s.append("");
        s.stats(CWD);
        s.append(&tc(8263.0, 13163.0, Some(&format!("{CWD}/big.js"))));
        assert_eq!(
            said(&s.stats(CWD), "save.leanctx").as_deref(),
            Some("8.3k 63%")
        );
        let mut s = Scenario::new(7);
        s.append("");
        s.stats(CWD);
        s.append(&tc(
            1_200_000.0,
            2_000_000.0,
            Some(&format!("{CWD}/huge.js")),
        ));
        assert_eq!(
            said(&s.stats(CWD), "save.leanctx").as_deref(),
            Some("1.2M 60%")
        );
    }

    #[test]
    fn no_log_or_no_cwd_means_no_value() {
        let mut s = Scenario::new(8);
        s.h.set_env("GAMEBAR_EVENTS", MISSING);
        assert!(!s.stats(CWD).has("save.leanctx"));
        let v = stats_values(
            &mut s.h,
            &obj! { "session_id" => "test" },
            &Value::Undefined,
        )
        .unwrap();
        assert!(!v.has("save.leanctx"));
    }

    #[test]
    fn llmlingua_savings_of_this_session() {
        let mut s = Scenario::new(9);
        s.h.set_env("GAMEBAR_EVENTS", MISSING);
        let lingua = |s: &mut Scenario, json: &str| {
            s.h.put("/sb/ling.json", json);
            s.h.set_env("GAMEBAR_LLMLINGUA", "/sb/ling.json");
            s.stats(CWD)
        };
        let v = lingua(
            &mut s,
            r#"{"sessions":{"test":{"runs":3,"tokens_saved":1234,"last_ratio":1.3}}}"#,
        );
        assert_eq!(said(&v, "save.lingua").as_deref(), Some("1.2k 23%"));
        assert_eq!(math_round(v.at("save.lingua.share").to_number()), 23.0);
        let v = lingua(
            &mut s,
            r#"{"sessions":{"test":{"tokens_saved":2048,"last_saved_pct":75}}}"#,
        );
        assert_eq!(said(&v, "save.lingua").as_deref(), Some("2.0k 75%"));
        assert_eq!(v.at("save.lingua.share").as_num(), Some(75.0));
        let v = lingua(&mut s, r#"{"sessions":{"test":{"tokens_saved":500}}}"#);
        assert_eq!(said(&v, "save.lingua").as_deref(), Some("500"));
        assert!(!v.has("save.lingua.share"));
        let v = lingua(
            &mut s,
            r#"{"sessions":{"test":{"tokens_saved":1234,"last_ratio":1.3333}}}"#,
        );
        assert_eq!(said(&v, "save.lingua").as_deref(), Some("1.2k 25%"));
        let v = lingua(
            &mut s,
            r#"{"sessions":{"someone-else":{"tokens_saved":9999,"last_ratio":5.0}}}"#,
        );
        assert!(
            !v.has("save.lingua"),
            "another session's block does not leak in"
        );
        let v = lingua(
            &mut s,
            r#"{"runs":5,"tokens_saved_total":4242,"last_ratio":2.1}"#,
        );
        assert!(!v.has("save.lingua"), "a lifetime-only file shows nothing");
        let v = lingua(&mut s, "{ not json ");
        assert!(!v.has("save.lingua"));
        // The raw session id is the key, not the file-system-safe one.
        s.h.put(
            "/sb/ling.json",
            r#"{"sessions":{"abc.def:99":{"tokens_saved":1500,"last_ratio":2.0}}}"#,
        );
        let v = stats_values(
            &mut s.h,
            &obj! { "session_id" => "abc.def:99" },
            &Value::str(CWD),
        )
        .unwrap();
        assert_eq!(said(&v, "save.lingua").as_deref(), Some("1.5k 50%"));
    }
}
