//! Session values from the statusline payload (`build_values`), and the advisor reading from the
//! session transcript (`advisor_info`, `god_flash`).
//!
//! git is not spawned here: the async hook snapshots it into the journal, and `build_values` reads
//! the folded snapshot from the state's `git`, so the render path stays free of blocking spawns.

use serde_json::{Map, Value, json};

use crate::ansi::pyround;
use crate::dirs::{read_json, session_paths};
use crate::host::{Host, observe};
use crate::json::{is_set, num, num_text, parse, stringify, text};
use crate::path::Platform;

use super::value::{Item, MetricValue, Values, put};

/// Seconds the mugshot stays god after an advisor consult lands.
pub const GOD_FLASH: f64 = 3.0;

/// The most code points a name keeps, so an oversized repo or branch name cannot blow up a box's
/// width; whatever draws the name fits it to its place.
const NAME_CLIP: usize = 60;

/// A display label clipped to at most `n` code points, ending with … when cut.
pub fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(n.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// The model id without a `[...]` that ends it (`[1m]`).
fn strip_bracket_suffix(id: &str) -> &str {
    match id.find('[') {
        Some(at) if id.ends_with(']') => &id[..at],
        _ => id,
    }
}

/// A model id as a display name: `claude-opus-5-5[1m]` -> `Opus 5.5`. None when the id has no
/// tier.
fn pretty_model(id: &str) -> Option<String> {
    let id = strip_bracket_suffix(id).replacen("claude-", "", 1);
    let (tier, version) = id.split_once('-').unwrap_or((&id, ""));
    let mut letters = tier.chars();
    let first = letters.next()?.to_uppercase();
    let name = format!("{first}{} {}", letters.as_str(), version.replace('-', "."));
    Some(name.trim().to_owned())
}

/// What the transcript's tail says of the advisor.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Advisor {
    pub model: Option<String>,
    /// The timestamp of its last consult.
    pub consulted: Option<String>,
}

/// The advisor's model and last consult in the transcript at `p`. A recorded render keeps only
/// these two values, never the transcript. The tail is read each time; keeping the result in memory
/// until the transcript's size or time changed would give the same result.
pub fn advisor_info<H: Host + ?Sized>(host: &mut H, p: &str) -> Result<Advisor, String> {
    let read = observe(host, "advisor", |h| {
        let a = read_advisor(h, p).unwrap_or_default();
        Ok(json!([a.model, a.consulted]))
    })?;
    let field = |i: usize| Some(text(&read[i]).to_owned()).filter(|s| !s.is_empty());
    Ok(Advisor {
        model: field(0),
        consulted: field(1),
    })
}

fn read_advisor<H: Host + ?Sized>(host: &mut H, p: &str) -> Option<Advisor> {
    let st = host.stat(p).ok().filter(|st| !st.is_dir)?;
    let bytes = host.read(p).ok()?;
    let end = (st.size as usize).min(bytes.len());
    let start = end.saturating_sub(65536);
    let chunk = String::from_utf8_lossy(&bytes[start..end]);
    let mut found = Advisor::default();
    for ln in chunk.split('\n') {
        if !ln.contains("advisorModel") && !ln.contains("advisor_tool_result") {
            continue;
        }
        let Some(o) = parse(ln) else { continue };
        if let Some(model) = o["advisorModel"].as_str().filter(|m| !m.is_empty()) {
            found.model = pretty_model(model); // the last one wins
        }
        let mut blocks = o["message"]["content"].as_array().into_iter().flatten();
        if blocks.any(|b| b["type"] == "advisor_tool_result")
            && let Some(at) = o["timestamp"].as_str()
        {
            found.consulted = Some(at.to_owned());
        }
    }
    Some(found)
}

/// Until when the god face shows: a consult seen for the first time after the first scan starts a
/// flash of `GOD_FLASH` seconds. Kept in the session's advisor file.
pub fn god_flash<H: Host + ?Sized>(
    host: &mut H,
    session_id: &str,
    consulted: Option<&str>,
    now: f64,
) -> f64 {
    let cache = session_paths(host, session_id).adv;
    let mut c = match read_json(host, &cache) {
        Some(Value::Object(o)) => o,
        _ => Map::new(),
    };
    if let Some(at) = consulted
        && c.get("seen").is_none_or(|seen| seen != at)
    {
        if c.contains_key("seen") {
            // not the first scan: a fresh consult
            c.insert("god_until".into(), num(now + GOD_FLASH));
        }
        c.insert("seen".into(), json!(at));
        let _ = host.write(&cache, stringify(&Value::Object(c.clone())).as_bytes());
    }
    c.get("god_until").and_then(Value::as_f64).unwrap_or(0.0)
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

/// The session's values, raw: numbers, plain text, names that may link, lists without icons.
/// Durations are in seconds and the cost in dollars: whatever draws them formats them, so a narrow
/// bar can choose the compact form.
pub fn build_values<H: Host + ?Sized>(host: &H, data: &Value, git: &Value, now: f64) -> Values {
    use MetricValue::{Count, Duration, Money, Percent};
    let mut v = Values::new();
    let context = &data["context_window"];
    let used = |w: &Value| w["used_percentage"].as_f64().map(pyround);
    put(&mut v, "context.used", Percent, used(context));
    let limits = &data["rate_limits"];
    let (five, seven) = (&limits["five_hour"], &limits["seven_day"]);
    put(&mut v, "limits.per5h", Percent, used(five));
    put(&mut v, "limits.per7d", Percent, used(seven));
    let reset = |w: &Value| {
        let at = w["resets_at"].as_f64().filter(|at| *at != 0.0)?;
        Some((at - now).round().max(0.0))
    };
    put(&mut v, "limits.reset5h", Duration, reset(five));
    put(&mut v, "limits.reset7d", Duration, reset(seven));
    let cost = &data["cost"];
    let spent = cost["total_cost_usd"].as_f64().map(|usd| usd.max(0.0));
    put(&mut v, "session.cost", Money, spent);
    let ms = cost["total_duration_ms"].as_f64();
    let secs = ms.map(|ms| (ms / 1000.0).round().max(0.0));
    put(&mut v, "session.duration", Duration, secs);
    let (added, removed) = (&cost["total_lines_added"], &cost["total_lines_removed"]);
    if added.is_number() || removed.is_number() {
        put(&mut v, "git.added", Count, added.as_f64().unwrap_or(0.0));
        put(
            &mut v,
            "git.removed",
            Count,
            removed.as_f64().unwrap_or(0.0),
        );
    }

    let display = text(&data["model"]["display_name"]);
    if !display.is_empty() {
        let name = display.split(" (").next().unwrap_or("");
        v.insert("model.name", MetricValue::text(name));
    }
    let effort = text(&data["effort"]["level"]);
    if !effort.is_empty() {
        v.insert("model.effort", MetricValue::Enum(effort.to_owned()));
    }
    if let Some(n) = context["context_window_size"].as_f64().filter(|n| *n > 0.0) {
        let window = if n >= 1_000_000.0 {
            format!("{}M", num_text((n / 1_000_000.0).floor()))
        } else {
            format!("{}K", num_text((n / 1000.0).floor()))
        };
        v.insert("context.size", MetricValue::text(window));
    }
    let modes: Vec<Item> = [
        ("thinking", data["thinking"].get("enabled")),
        ("fast", data.get("fast_mode")),
    ]
    .into_iter()
    .filter_map(|(mode, on)| {
        let state = if is_set(on?) { "on" } else { "off" };
        Some(Item {
            key: mode.to_owned(),
            fields: vec![("state", MetricValue::Enum(state.to_owned()))],
        })
    })
    .collect();
    if !modes.is_empty() {
        v.insert("model.mode", MetricValue::Items(modes));
    }
    let style = text(&data["output_style"]["name"]);
    if !style.is_empty() {
        v.insert("model.style", MetricValue::Enum(style.to_owned()));
    }

    // The name is set only by /rename or --name.
    let (name, id) = (text(&data["session_name"]), text(&data["session_id"]));
    if !name.is_empty() {
        let name = MetricValue::text(clip(name, NAME_CLIP));
        v.insert("session.id", name.clone());
        v.insert("session.title", name);
    } else if !id.is_empty() {
        v.insert("session.id", MetricValue::text(clip(id, NAME_CLIP)));
    }

    let workspace = &data["workspace"];
    let cwd = folder(data);
    if !cwd.is_empty() {
        let base = host.paths().basename(cwd.trim_end_matches(['/', '\\']));
        let name = if base.is_empty() { cwd } else { &base };
        v.insert(
            "project.folder",
            MetricValue::Text {
                text: clip(name, NAME_CLIP),
                url: file_url(host, cwd),
            },
        );
        git_values(git, &workspace["repo"], &mut v);
    }

    let pr = &data["pr"];
    let url = Some(text(&pr["url"])).filter(|u| !u.is_empty());
    let number = pr["number"].as_u64().filter(|n| *n > 0);
    if number.is_some() || url.is_some() {
        let state = Some(text(&pr["review_state"])).filter(|s| !s.is_empty());
        let label = match number {
            Some(n) => format!("#{n}"),
            None => state.unwrap_or("PR").to_owned(),
        };
        v.insert(
            "git.pr",
            MetricValue::Text {
                text: label,
                url: url.map(str::to_owned),
            },
        );
    }
    v
}

/// The session's working directory, "" when the payload names none.
pub fn folder(data: &Value) -> &str {
    match text(&data["cwd"]) {
        "" => text(&data["workspace"]["current_dir"]),
        cwd => cwd,
    }
}

/// The git values of the folded snapshot `{ br, lr, st }`, which is probed off the render path;
/// the branch links to `repo`'s host.
fn git_values(git: &Value, repo: &Value, v: &mut Values) {
    use MetricValue::{Count, Counts};
    let branch = text(&git["br"]);
    if !branch.is_empty() {
        let parts = [&repo["host"], &repo["owner"], &repo["name"]].map(text);
        let known = parts.iter().all(|p| !p.is_empty());
        let [site, owner, name] = parts;
        v.insert(
            "git.branch",
            MetricValue::Text {
                text: clip(branch, NAME_CLIP),
                url: known.then(|| format!("https://{site}/{owner}/{name}/tree/{branch}")),
            },
        );
    }
    let upstream = text(&git["lr"])
        .split_once('\t')
        .and_then(|(behind, ahead)| {
            let commits = |s: &str| s.trim().parse::<f64>().ok().filter(|n| n.is_finite());
            Some((commits(behind)?, commits(ahead)?))
        });
    if let Some((behind, ahead)) = upstream {
        v.insert("git.behind", Count(behind));
        v.insert("git.ahead", Count(ahead));
    }
    let lines = git["st"].as_str().map(str::lines);
    let changed = lines.map(|l| l.filter(|l| !l.trim().is_empty()).count() as f64);
    put(v, "git.changed", Count, changed);
    // The changed-file count and pull/push on one line: files first, then pull/push.
    let mut work = Vec::new();
    work.extend(changed.map(|n| ("changed", n)));
    if let Some((behind, ahead)) = upstream {
        work.extend([("behind", behind), ("ahead", ahead)]);
    }
    if !work.is_empty() {
        v.insert("git.work", Counts(work));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_clip_by_code_point() {
        assert_eq!(clip("abcdef", 4), "abc…");
        assert_eq!(clip("abcd", 4), "abcd");
        assert_eq!(clip("😀😀😀", 2), "😀…");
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
                lines.push(stringify(&json!({ "type": "x", "pad": pad })));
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
            let a = advisor_info(h, p).unwrap();
            (a.model, a.consulted)
        };
        // The expected results for these files.
        assert_eq!(
            info(&mut h, "/t/a.jsonl"),
            (
                Some("Sonnet 5.5".to_owned()),
                Some("2026-11-01T10:06:00.000Z".to_owned())
            )
        );
        assert_eq!(info(&mut h, "/t/b.jsonl"), (None, None));
        assert_eq!(info(&mut h, "/t/missing.jsonl"), (None, None));
        assert_eq!(info(&mut h, ""), (None, None));
    }

    #[test]
    fn model_ids_read_as_display_names() {
        assert_eq!(pretty_model("claude-opus-5-5[1m]").unwrap(), "Opus 5.5");
        assert_eq!(pretty_model("claude-fable-5-2").unwrap(), "Fable 5.2");
        assert_eq!(pretty_model("sonnet").unwrap(), "Sonnet");
        assert_eq!(pretty_model("x[a][b]").unwrap(), "X");
        assert_eq!(pretty_model("-opus"), None);
    }
}
