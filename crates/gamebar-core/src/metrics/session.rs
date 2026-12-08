//! Session values from the statusline payload (`build_values`), and the advisor reading from the
//! session transcript (`advisor_info`, `god_flash`).
//!
//! git is not spawned here: the async hook snapshots it into the journal, and `build_values` reads
//! the folded snapshot from the state's `git`, so the render path stays free of blocking spawns.

use crate::ansi::pyround;
use crate::dirs::session_paths;
use crate::host::{Host, observe};
use crate::js::{Obj, Value, js_trim, json_parse, json_stringify, math_round, pad_start};
use crate::path::Platform;

use super::ops::{has, js_max, nts, num_truthy, or, or_empty};

/// Seconds the mugshot stays god after an advisor consult lands.
pub const GOD_FLASH: f64 = 3.0;

/// A display label clipped to at most `n` code points, ending with … when cut, so an oversized
/// repo or branch name cannot blow up a box's width.
pub fn clip(s: &Value, n: usize) -> String {
    let s = s.to_js_string();
    if s.chars().count() > n {
        let mut out: String = s.chars().take(n.saturating_sub(1)).collect();
        out.push('…');
        out
    } else {
        s
    }
}

/// A duration in seconds as `1d2h`, `3h04m`, `5m` or `6s`.
pub fn dur(secs_f: f64) -> String {
    let mut secs = js_max(0.0, secs_f.trunc());
    let d = (secs / 86400.0).floor();
    secs %= 86400.0;
    let h = (secs / 3600.0).floor();
    secs %= 3600.0;
    let m = (secs / 60.0).floor();
    let s = secs % 60.0;
    if num_truthy(d) {
        return format!("{}d{}h", nts(d), nts(h));
    }
    if num_truthy(h) {
        return format!("{}h{}m", nts(h), pad_start(&nts(m), 2, "0"));
    }
    if num_truthy(m) {
        return format!("{}m", nts(m));
    }
    format!("{}s", nts(s))
}

/// Text that links somewhere travels as `{ text, url }`; whatever draws it makes the link.
fn linked(text: Value, url: &Value) -> Value {
    let mut o = Obj::new();
    o.set("text", text);
    o.set("url", or(url, Value::Null));
    Value::Obj(o)
}

/// `mid.replace(/\[.*?\]$/, "")`: the first `[` from which the rest, free of line terminators,
/// ends the string with `]`, is cut off with that rest.
fn strip_bracket_suffix(mid: &str) -> &str {
    if !mid.ends_with(']') {
        return mid;
    }
    let body_end = mid.len() - 1;
    for (i, c) in mid.char_indices() {
        if c != '[' || i >= body_end {
            continue;
        }
        let inner = &mid[i + 1..body_end];
        if !inner.contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
            return &mid[..i];
        }
    }
    mid
}

/// A model id as a display name: `claude-opus-5-5[1m]` -> `Opus 5.5`. Fails as JavaScript does when
/// the id's first part is empty.
fn pretty_model(mid: &str) -> Result<String, String> {
    let mid = strip_bracket_suffix(mid).replacen("claude-", "", 1);
    let parts: Vec<&str> = mid.split('-').collect();
    let first = parts[0];
    let Some(c) = first.chars().next() else {
        return Err("Cannot read properties of undefined (reading 'toUpperCase')".into());
    };
    // `parts[0][0]` is one UTF-16 unit: a character outside the BMP is left as it is.
    let head: String = if c.len_utf16() == 1 {
        c.to_uppercase().collect()
    } else {
        c.to_string()
    };
    let text = format!("{head}{} {}", &first[c.len_utf8()..], parts[1..].join("."));
    Ok(js_trim(&text).to_string())
}

/// `[model, timestamp]` of the advisor's last consult in the transcript at `p`, `[null, null]`
/// when there is none. A recorded render keeps only these two values, never the transcript.
/// (3.x kept the result in memory until the transcript's size or time changed; the result is the
/// same, so the port reads the tail each time.)
pub fn advisor_info<H: Host + ?Sized>(host: &mut H, p: &Value) -> Result<Value, String> {
    observe(host, "advisor", |h| read_advisor(h, p))
}

fn read_advisor<H: Host + ?Sized>(host: &mut H, p: &Value) -> Result<Value, String> {
    let none = || Value::Arr(vec![Value::Null, Value::Null]);
    let Some(p) = p.as_str() else {
        return Ok(none());
    };
    let Ok(st) = host.stat(p) else {
        return Ok(none());
    };
    if st.is_dir {
        return Ok(none());
    }
    let Ok(bytes) = host.read(p) else {
        return Ok(none());
    };
    // The last 64 KiB.
    let end = (st.size as usize).min(bytes.len());
    let start = end.saturating_sub(65536);
    let chunk = String::from_utf8_lossy(&bytes[start..end]);
    let mut model = Value::Null;
    let mut res_ts = Value::Null;
    for ln in chunk.split('\n') {
        if !ln.contains("advisorModel") && !ln.contains("advisor_tool_result") {
            continue;
        }
        let Ok(o) = json_parse(ln) else { continue };
        if o.get("advisorModel").truthy() {
            model = o.get("advisorModel").clone(); // the last one wins
        }
        let msg = o.get("message");
        let c = if msg.truthy() {
            msg.get("content")
        } else {
            &crate::js::UNDEFINED
        };
        if let Some(blocks) = c.as_arr()
            && blocks
                .iter()
                .any(|b| b.get("type").as_str() == Some("advisor_tool_result"))
        {
            res_ts = or(o.get("timestamp"), res_ts);
        }
    }
    let name = if model.truthy() {
        Value::Str(pretty_model(&model.to_js_string())?)
    } else {
        Value::Null
    };
    Ok(Value::Arr(vec![name, res_ts]))
}

/// Until when the god face shows: a consult seen for the first time after the first scan starts a
/// flash of `GOD_FLASH` seconds. Kept in the session's advisor file.
pub fn god_flash<H: Host + ?Sized>(host: &mut H, data: &Value, adv_ts: &Value, now: f64) -> Value {
    let cache = session_paths(host, data.get("session_id")).adv;
    // (A file holding JSON that is not an object made 3.x throw here; it counts as empty.)
    let mut c = match host.read_text(&cache).ok().map(|t| json_parse(&t)) {
        Some(Ok(Value::Obj(o))) => o,
        _ => Obj::new(),
    };
    if adv_ts.truthy() && !adv_ts.strict_eq(c.at("seen")) {
        if c.has("seen") {
            // not the first scan: a fresh consult
            c.set("god_until", Value::Num(now + GOD_FLASH));
        }
        c.set("seen", adv_ts.clone());
        if let Some(text) = json_stringify(&Value::Obj(c.clone()), "") {
            let _ = host.write(&cache, text.as_bytes());
        }
    }
    or(c.at("god_until"), Value::Num(0.0))
}

/// Node's `url.pathToFileURL(p).href` for the render's platform, or None where it throws.
pub fn file_url<H: Host + ?Sized>(host: &H, p: &str) -> Option<String> {
    let win = host.platform() == Platform::Win32;
    if win && p.starts_with("\\\\") {
        // UNC: \\server\share\resource
        let rest = &p[2..];
        let end = rest.find('\\')?;
        if end == 0 {
            return None;
        }
        let hostname = rest[..end].to_ascii_lowercase();
        let path = rest[end..].replace('\\', "/");
        return Some(format!("file://{hostname}{}", encode_path(&path, win)));
    }
    let paths = host.paths();
    let mut resolved = paths.resolve(&[p]);
    // Node resolves a rooted path without a drive (`\x`) onto the current directory's drive;
    // `Paths::resolve` leaves the drive out.
    if win && resolved.starts_with('\\') && !resolved.starts_with("\\\\") {
        let cwd = &paths.cwd;
        let b = cwd.as_bytes();
        if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
            resolved = format!("{}{resolved}", &cwd[..2]);
        }
    }
    // `resolve` strips a trailing separator; the URL keeps it.
    let last = p.chars().last();
    if (last == Some('/') || (win && last == Some('\\'))) && !resolved.ends_with(paths.sep()) {
        resolved.push('/');
    }
    if win {
        let path = resolved.replace('\\', "/");
        Some(format!("file:///{}", encode_path(&path, win)))
    } else {
        Some(format!("file://{}", encode_path(&resolved, win)))
    }
}

/// The percent-encoding Node applies to a file URL's path: control characters, space,
/// `"#%<>?[]^`{|}~`, DEL, a backslash on POSIX, and every non-ASCII character as UTF-8 bytes.
fn encode_path(path: &str, win: bool) -> String {
    let mut out = String::with_capacity(path.len());
    let mut buf = [0u8; 4];
    for c in path.chars() {
        let escape = match c {
            '\0'..=' '
            | '"'
            | '#'
            | '%'
            | '<'
            | '>'
            | '?'
            | '['
            | ']'
            | '^'
            | '`'
            | '{'
            | '|'
            | '}'
            | '~'
            | '\u{7f}' => true,
            '\\' => !win,
            c => !c.is_ascii(),
        };
        if escape {
            for b in c.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{b:02X}"));
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `[label, "on" | "off"]`
fn switch(label: &str, on: bool) -> Value {
    Value::Arr(vec![
        Value::str(label),
        Value::str(if on { "on" } else { "off" }),
    ])
}

/// `[label, value]`
fn pair(label: &str, v: &Value) -> Value {
    Value::Arr(vec![Value::str(label), v.clone()])
}

/// The session's values, raw: numbers, plain text, `{ text, url }` for links, lists without icons
/// (see the catalogue). Durations are in seconds and the cost in dollars: whatever draws them
/// formats them, so a narrow bar can choose the compact form.
pub fn build_values<H: Host + ?Sized>(host: &H, data: &Value, git: &Value, now: f64) -> Obj {
    let mut v = Obj::new();
    let cw = or_empty(data.get("context_window"));
    if has(&cw, "used_percentage") {
        v.set(
            "context.hp",
            Value::Num(pyround(cw.get("used_percentage").to_number())),
        );
    }
    let rl = or_empty(data.get("rate_limits"));
    let five = rl.get("five_hour");
    let seven = rl.get("seven_day");
    if five.truthy() {
        v.set(
            "ratelimit.5h",
            Value::Num(pyround(five.get("used_percentage").to_number())),
        );
    }
    if seven.truthy() {
        v.set(
            "ratelimit.7d",
            Value::Num(pyround(seven.get("used_percentage").to_number())),
        );
    }
    let reset = |w: &Value| js_max(0.0, math_round(w.get("resets_at").to_number() - now));
    if five.truthy() && five.get("resets_at").truthy() {
        v.set("usage.reset5h", Value::Num(reset(five)));
    }
    if seven.truthy() && seven.get("resets_at").truthy() {
        v.set("usage.reset7d", Value::Num(reset(seven)));
    }
    let cost = or_empty(data.get("cost"));
    if let Some(usd) = cost
        .get("total_cost_usd")
        .as_num()
        .filter(|n| n.is_finite())
    {
        v.set("cost.total", Value::Num(js_max(0.0, usd)));
    }
    if let Some(ms) = cost
        .get("total_duration_ms")
        .as_num()
        .filter(|n| n.is_finite())
    {
        v.set(
            "sys.session",
            Value::Num(js_max(0.0, math_round(ms / 1000.0))),
        );
    }
    if has(&cost, "total_lines_added") || has(&cost, "total_lines_removed") {
        v.set(
            "loc.added",
            or(cost.get("total_lines_added"), Value::Num(0.0)),
        );
        v.set(
            "loc.removed",
            or(cost.get("total_lines_removed"), Value::Num(0.0)),
        );
    }

    let m = or_empty(data.get("model"));
    let display = m.get("display_name");
    if display.truthy() {
        let name = display.to_js_string();
        v.set(
            "model.name",
            Value::str(name.split(" (").next().unwrap_or("")),
        );
    }
    let eff = or_empty(data.get("effort"));
    if eff.get("level").truthy() {
        v.set("model.effort", eff.get("level").clone());
    }
    let cwm = cw.get("context_window_size");
    if cwm.truthy() {
        let n = cwm.to_number();
        let window = if n >= 1_000_000.0 {
            format!("{}M", nts((n / 1_000_000.0).floor()))
        } else {
            format!("{}K", nts((n / 1000.0).floor()))
        };
        v.set("model.window", Value::Str(window));
    }
    let th = or_empty(data.get("thinking"));
    let mut mode = Vec::new();
    if has(&th, "enabled") {
        mode.push(switch("thinking", th.get("enabled").truthy()));
    }
    if has(data, "fast_mode") {
        mode.push(switch("fast", data.get("fast_mode").truthy()));
    }
    if !mode.is_empty() {
        v.set("model.mode", Value::Arr(mode));
    }
    let style = or_empty(data.get("output_style"));
    if style.get("name").truthy() {
        v.set("model.style", style.get("name").clone());
    }

    let workspace = or_empty(data.get("workspace"));
    let repo = or_empty(workspace.get("repo"));
    let mut repo_url = String::new();
    if repo.get("host").truthy() && repo.get("owner").truthy() && repo.get("name").truthy() {
        repo_url = format!(
            "https://{}/{}/{}",
            repo.get("host").to_js_string(),
            repo.get("owner").to_js_string(),
            repo.get("name").to_js_string()
        );
    }

    // session_name is set only by /rename or --name. Clipped generously, not to a box's width:
    // the renderer fits each field to its box.
    let sname = or(data.get("session_name"), data.get("session_id").clone());
    if sname.truthy() {
        v.set("session.name", Value::Str(clip(&sname, 60)));
    }
    if data.get("session_name").truthy() {
        // a real name only, never the id
        v.set(
            "session.title",
            Value::Str(clip(data.get("session_name"), 60)),
        );
    }

    let cwd = or(data.get("cwd"), workspace.get("current_dir").clone());
    if cwd.truthy() {
        let text = cwd.to_js_string();
        let trimmed = text.trim_end_matches(['/', '\\']);
        let base = host.paths().basename(trimmed);
        let name = if base.is_empty() {
            clip(&cwd, 60)
        } else {
            clip(&Value::Str(base), 60)
        };
        let url = match cwd.as_str().and_then(|p| file_url(host, p)) {
            Some(u) => Value::Str(u),
            None => Value::Null,
        };
        v.set("loc.cwd", linked(Value::Str(name), &url));
        // The git fields come from the folded snapshot the async hook wrote.
        let g = or_empty(git);
        let field = |k: &str| match g.get(k) {
            Value::Undefined => Value::Null,
            x => x.clone(),
        };
        let (br, lr, st) = (field("br"), field("lr"), field("st"));
        if br.truthy() {
            let url = if repo_url.is_empty() {
                Value::Null
            } else {
                Value::Str(format!("{repo_url}/tree/{}", br.to_js_string()))
            };
            v.set("git.branch", linked(Value::Str(clip(&br, 60)), &url));
        }
        if let Some(lr) = lr.as_str()
            && lr.contains('\t')
        {
            let mut parts = lr.split('\t');
            let behind = parts.next().unwrap_or("");
            let ahead = parts.next().unwrap_or("");
            v.set(
                "git.behind",
                Value::Num(crate::js::string_to_number(behind)),
            );
            v.set("git.ahead", Value::Num(crate::js::string_to_number(ahead)));
        }
        if let Some(st) = st.as_str() {
            let n = st.split('\n').filter(|l| !js_trim(l).is_empty()).count();
            v.set("git.status", Value::Num(n as f64));
        }
        // The changed-file count and pull/push on one line: files first, then pull/push.
        let mut work = Vec::new();
        if v.has("git.status") {
            work.push(pair("changed", v.at("git.status")));
        }
        if v.has("git.behind") {
            work.push(pair("behind", v.at("git.behind")));
            work.push(pair("ahead", v.at("git.ahead")));
        }
        if !work.is_empty() {
            v.set("git.work", Value::Arr(work));
        }
    }

    let pr = or_empty(data.get("pr"));
    if pr.get("number").truthy() || pr.get("url").truthy() {
        let label = if pr.get("number").truthy() {
            Value::Str(format!("#{}", pr.get("number").to_js_string()))
        } else {
            or(pr.get("review_state"), Value::str("PR"))
        };
        v.set("pr.state", linked(label, pr.get("url")));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_read_as_3x_prints_them() {
        assert_eq!(dur(5.9), "5s");
        assert_eq!(dur(125.0), "2m");
        assert_eq!(dur(3600.0 + 240.0), "1h04m");
        assert_eq!(dur(90000.0), "1d1h");
        assert_eq!(dur(-3.0), "0s");
        assert_eq!(dur(f64::NAN), "NaNs");
    }

    #[test]
    fn labels_clip_by_code_point() {
        assert_eq!(clip(&Value::str("abcdef"), 4), "abc…");
        assert_eq!(clip(&Value::str("abcd"), 4), "abcd");
        assert_eq!(clip(&Value::str("😀😀😀"), 2), "😀…");
    }

    #[test]
    fn file_urls_match_node() {
        use crate::metrics::testhost::MemHost;
        // What Node's url.pathToFileURL gives (the process's directory D:\Smeti\Dev\Claude\x).
        let win = MemHost::windows("D:\\Smeti\\Dev\\Claude\\x");
        for (p, want) in [
            ("C:\\Users\\x\\proj", "file:///C:/Users/x/proj"),
            (
                "D:/Smeti/Dev/Claude/proj",
                "file:///D:/Smeti/Dev/Claude/proj",
            ),
            (
                "C:\\a b\\Účet%#?;{}<>`\"^|[]'~!$&()*+,=@\t",
                "file:///C:/a%20b/%C3%9A%C4%8Det%25%23%3F;%7B%7D%3C%3E%60%22%5E%7C%5B%5D'%7E!$&()*+,=@%09",
            ),
            ("C:\\a\\", "file:///C:/a/"),
            ("C:/a/", "file:///C:/a/"),
            (
                "relative\\dir",
                "file:///D:/Smeti/Dev/Claude/x/relative/dir",
            ),
            ("\\\\server\\share\\dir", "file://server/share/dir"),
            ("\\\\server\\share", "file://server/share"),
            ("/x/y", "file:///D:/x/y"),
            ("C:\\a\\..\\b\\.\\c", "file:///C:/b/c"),
        ] {
            assert_eq!(file_url(&win, p).as_deref(), Some(want), "{p}");
        }
        let posix = MemHost::new(); // the process's directory /work
        for (p, want) in [
            ("/home/u/proj", "file:///home/u/proj"),
            (
                "/home/u/a b/Účet%#?\\x",
                "file:///home/u/a%20b/%C3%9A%C4%8Det%25%23%3F%5Cx",
            ),
            ("/home/u/", "file:///home/u/"),
            ("rel/dir", "file:///work/rel/dir"),
            ("/a/\u{1}\u{7f}", "file:///a/%01%7F"),
            ("/😀", "file:///%F0%9F%98%80"),
            ("/a/../b/./c//d", "file:///b/c/d"),
        ] {
            assert_eq!(file_url(&posix, p).as_deref(), Some(want), "{p}");
        }
    }

    #[test]
    fn the_advisor_reading_comes_from_the_transcripts_tail() {
        use crate::metrics::testhost::MemHost;
        // A model line, then more than 64 KiB of other lines (cut inside a two-byte character).
        let transcript = |tail: &str| {
            let mut lines =
                vec![r#"{"advisorModel":"claude-haiku-4-5","timestamp":"t0"}"#.to_string()];
            for i in 0..70 {
                let pad = format!("{}{i}", "é".repeat(499));
                lines.push(
                    json_stringify(&crate::obj! { "type" => "x", "pad" => pad }, "").unwrap(),
                );
            }
            lines.join("\n") + "\n" + tail
        };
        let tail = [
            r#"{"advisorModel":"claude-opus-5-5[1m]"}"#,
            "not json advisorModel {",
            "{\"advisorModel\":\"claude-sonnet-5-5\",\"message\":{\"content\":[{\"type\":\"advisor_tool_result\"}]},\"timestamp\":\"2026-11-01T10:05:00.000Z\"}\r",
            r#"{"message":{"content":[{"type":"text"},{"type":"advisor_tool_result"}]},"timestamp":"2026-11-01T10:06:00.000Z"}"#,
            r#"{"message":{"content":[{"type":"advisor_tool_result"}]}}"#,
            "",
        ]
        .join("\n");
        let mut h = MemHost::new();
        h.put("/t/a.jsonl", &transcript(&tail));
        h.put("/t/b.jsonl", &transcript(""));
        assert_eq!(h.text("/t/b.jsonl").unwrap().len(), 71583);
        let info = |h: &mut MemHost, p: &str| {
            json_stringify(&advisor_info(h, &Value::str(p)).unwrap(), "").unwrap()
        };
        // What 3.x's advisorInfo gives for the same files.
        assert_eq!(
            info(&mut h, "/t/a.jsonl"),
            r#"["Sonnet 5.5","2026-11-01T10:06:00.000Z"]"#
        );
        assert_eq!(info(&mut h, "/t/b.jsonl"), "[null,null]");
        assert_eq!(info(&mut h, "/t/missing.jsonl"), "[null,null]");
        assert_eq!(info(&mut h, ""), "[null,null]");
    }

    #[test]
    fn model_ids_read_as_display_names() {
        assert_eq!(pretty_model("claude-opus-5-5[1m]").unwrap(), "Opus 5.5");
        assert_eq!(pretty_model("claude-fable-5-2").unwrap(), "Fable 5.2");
        assert_eq!(pretty_model("sonnet").unwrap(), "Sonnet");
        assert_eq!(pretty_model("x[a][b]").unwrap(), "X");
        assert!(pretty_model("-opus").is_err());
    }
}
