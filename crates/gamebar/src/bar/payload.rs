//! The statusLine payload the bar process composes from what the mod can read, in the shape Claude
//! Code hands a statusLine command, so the render reads the same input either way.
//!
//! | payload field | from |
//! |---|---|
//! | `session_id` | `$.session.id()` |
//! | `cwd`, `workspace.current_dir` | `$.session.cwd()` |
//! | `transcript_path` | `$.session.info().transcriptPath` (left out when empty) |
//! | `model.display_name` | `$.session.model()` |
//! | `workspace.repo.{host, owner, name}` | parsed from `$.session.repo().remote` |
//! | `context_window.used_percentage` | `usage().context.percent` |
//! | `context_window.context_window_size` | `usage().context.window` |
//! | `context_window.total_input_tokens` | `usage().context.tokens` |
//! | `rate_limits.five_hour`, `rate_limits.seven_day` | `usage().rateLimits` of that `kind`: `percentUsed` as `used_percentage`, `resetsAt` (ISO 8601) as `resets_at` (seconds since the epoch) |
//! | `cost.total_cost_usd` | `usage().cost.usd` |
//! | `cost.total_duration_ms` | the process's clock minus `usage().startedAt` |
//! | `effort.level` | the `effort` of the main loop's `turn.step` |
//! | `effort.start` | the level the session starts with ([`super::effort`]), not a field of Claude Code's |
//! | `output_style.name` | the settings' `outputStyle` (`$.settings.read()`) |
//!
//! Every other field of the statusLine payload has no source under the mod and is left out,
//! never set to null or zero: the lines added and removed, the session name, the pull request,
//! the thinking and fast-mode flags among them. A source the mod has not answered yet is left out
//! the same way.

use std::collections::HashMap;

use serde_json::{Map, Value, json};

use super::effort::{self, Saved};
use super::lines::{SessionLine, ShimLine};

/// What the mod has told the process of its session.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModSession {
    pub id: Option<String>,
    pub cwd: Option<String>,
    pub transcript_path: Option<String>,
    pub model: Option<String>,
    pub remote: Option<String>,
    /// `$.session.usage()`, whole.
    pub usage: Option<Value>,
    pub effort: Option<String>,
    pub saved_efforts: Vec<Saved>,
    pub output_style: Option<String>,
    /// The forwarded variables the mod sees, over the process's own.
    pub env: HashMap<String, Option<String>>,
}

impl ModSession {
    /// Takes in what one shim line says of the session; true when the line was about it.
    pub fn apply(&mut self, line: &ShimLine) -> bool {
        match line {
            ShimLine::Session(s) => self.apply_session(s),
            ShimLine::Usage(u) => self.usage = Some(u.clone()),
            ShimLine::Env(env) => self.env.extend(env.clone()),
            ShimLine::Effort(level) => self.effort = level.clone(),
            ShimLine::SavedEfforts(saved) => self.saved_efforts.clone_from(saved),
            ShimLine::OutputStyle(name) => self.output_style = name.clone(),
            _ => return false,
        }
        true
    }

    fn apply_session(&mut self, s: &SessionLine) {
        let set = |held: &mut Option<String>, new: &Option<String>| {
            if let Some(v) = new {
                *held = Some(v.clone());
            }
        };
        set(&mut self.id, &s.id);
        set(&mut self.cwd, &s.cwd);
        set(&mut self.transcript_path, &s.transcript_path);
        set(&mut self.model, &s.model);
        if let Some(remote) = &s.remote {
            self.remote.clone_from(remote);
        }
    }
}

/// The statusLine payload of `s` at `now_ms` (milliseconds since the epoch); None until the mod
/// has named the session.
pub fn compose(s: &ModSession, now_ms: i64) -> Option<Value> {
    let id = s.id.as_ref()?;
    let mut p = Map::new();
    p.insert("session_id".into(), json!(id));
    let mut workspace = Map::new();
    if let Some(cwd) = &s.cwd {
        p.insert("cwd".into(), json!(cwd));
        workspace.insert("current_dir".into(), json!(cwd));
    }
    if let Some((host, owner, name)) = s.remote.as_deref().and_then(parse_remote) {
        workspace.insert(
            "repo".into(),
            json!({ "host": host, "owner": owner, "name": name }),
        );
    }
    if !workspace.is_empty() {
        p.insert("workspace".into(), Value::Object(workspace));
    }
    if let Some(t) = s.transcript_path.as_ref().filter(|t| !t.is_empty()) {
        p.insert("transcript_path".into(), json!(t));
    }
    if let Some(m) = &s.model {
        p.insert("model".into(), json!({ "display_name": m }));
    }
    if let Some(usage) = &s.usage {
        usage_fields(usage, now_ms, &mut p);
    }
    if let Some(level) = &s.effort {
        p.insert("effort".into(), json!({ "level": level }));
    } else if let Some(model) = &s.model {
        let env = s.env.get("CLAUDE_CODE_EFFORT_LEVEL").cloned().flatten();
        if let Some(level) = effort::at_start(model, env.as_deref(), &s.saved_efforts) {
            p.insert("effort".into(), json!({ "start": level }));
        }
    }
    if let Some(name) = &s.output_style {
        p.insert("output_style".into(), json!({ "name": name }));
    }
    Some(Value::Object(p))
}

/// The fields `$.session.usage()` gives: the context window, the rate limits and the cost.
fn usage_fields(usage: &Value, now_ms: i64, p: &mut Map<String, Value>) {
    let mut cw = Map::new();
    let context = &usage["context"];
    for (from, to) in [
        ("percent", "used_percentage"),
        ("window", "context_window_size"),
        ("tokens", "total_input_tokens"),
    ] {
        if let Some(n) = number(&context[from]) {
            cw.insert(to.into(), n);
        }
    }
    if !cw.is_empty() {
        p.insert("context_window".into(), Value::Object(cw));
    }

    let mut limits = Map::new();
    for w in usage["rateLimits"].as_array().into_iter().flatten() {
        let key = match w["kind"].as_str() {
            Some("five_hour") => "five_hour",
            Some("seven_day") => "seven_day",
            _ => continue,
        };
        let Some(used) = number(&w["percentUsed"]) else {
            continue;
        };
        let mut window = Map::new();
        window.insert("used_percentage".into(), used);
        if let Some(at) = w["resetsAt"].as_str().and_then(iso_seconds) {
            window.insert("resets_at".into(), json!(at));
        }
        limits.insert(key.into(), Value::Object(window));
    }
    if !limits.is_empty() {
        p.insert("rate_limits".into(), Value::Object(limits));
    }

    let mut cost = Map::new();
    if let Some(usd) = number(&usage["cost"]["usd"]) {
        cost.insert("total_cost_usd".into(), usd);
    }
    if let Some(started) = usage["startedAt"].as_f64().filter(|t| t.is_finite()) {
        let ms = (now_ms as f64 - started).max(0.0).round() as i64;
        cost.insert("total_duration_ms".into(), json!(ms));
    }
    if !cost.is_empty() {
        p.insert("cost".into(), Value::Object(cost));
    }
}

/// A finite number, as it came.
fn number(v: &Value) -> Option<Value> {
    v.as_f64().filter(|n| n.is_finite()).map(|_| v.clone())
}

/// The host, owner and name of a repository's remote URL: `https://host/owner/name.git`,
/// `ssh://user@host:port/owner/name`, `user@host:owner/name.git`. A path of more than two parts
/// keeps all but the last as the owner (a group and its subgroups). None for anything else, such
/// as a local path.
pub(super) fn parse_remote(url: &str) -> Option<(String, String, String)> {
    let url = url.trim();
    let (host, path) = if let Some((scheme, rest)) = url.split_once("://") {
        if !matches!(scheme, "https" | "http" | "ssh" | "git" | "git+ssh") {
            return None;
        }
        let (authority, path) = rest.split_once('/')?;
        let host = authority.rsplit('@').next()?;
        // A port, or an IPv6 address in brackets, is not part of the host's name.
        let host = match host.strip_prefix('[') {
            Some(v6) => v6.split(']').next()?,
            None => host.split(':').next()?,
        };
        (host, path)
    } else {
        // The scp-like form `user@host:path`; a Windows drive (`C:\x`) is not one.
        let (authority, path) = url.split_once(':')?;
        if authority.len() < 2 || authority.contains(['/', '\\']) || path.starts_with('\\') {
            return None;
        }
        (authority.rsplit('@').next()?, path)
    };
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let (owner, name) = path.rsplit_once('/')?;
    if host.is_empty() || owner.is_empty() || name.is_empty() {
        return None;
    }
    Some((host.to_owned(), owner.to_owned(), name.to_owned()))
}

/// Seconds since the epoch of an ISO 8601 time with a date, a time and a zone
/// (`2026-11-01T12:00:00Z`, `2026-11-01T12:00:00.250+01:00`); the fraction is dropped. None for
/// anything else.
pub fn iso_seconds(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    let num = |from: usize, len: usize| -> Option<i64> {
        let part = b.get(from..from + len)?;
        part.iter()
            .all(u8::is_ascii_digit)
            .then(|| std::str::from_utf8(part).ok()?.parse().ok())?
    };
    let sep = |at: usize, c: &[u8]| b.get(at).is_some_and(|x| c.contains(x));
    if !(sep(4, b"-") && sep(7, b"-") && sep(10, b"Tt ") && sep(13, b":") && sep(16, b":")) {
        return None;
    }
    let (year, month, day) = (num(0, 4)?, num(5, 2)?, num(8, 2)?);
    let (hour, minute, second) = (num(11, 2)?, num(14, 2)?, num(17, 2)?);
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    let mut at = 19;
    if sep(at, b".,") {
        at += 1;
        while b.get(at).is_some_and(u8::is_ascii_digit) {
            at += 1;
        }
    }
    let offset = match b.get(at) {
        Some(b'Z' | b'z') if at + 1 == b.len() => 0,
        Some(&c @ (b'+' | b'-')) if at + 6 == b.len() && sep(at + 3, b":") => {
            let minutes = num(at + 1, 2)? * 60 + num(at + 4, 2)?;
            if c == b'+' { minutes } else { -minutes }
        }
        _ => return None,
    };
    let days = days_from_civil(year, month, day);
    Some(days * 86_400 + hour * 3600 + minute * 60 + second - offset * 60)
}

/// Days from 1970-01-01 to the given day of the proleptic Gregorian calendar.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_times_read_as_seconds() {
        assert_eq!(iso_seconds("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(iso_seconds("2026-11-01T12:00:00Z"), Some(1_793_534_400));
        assert_eq!(iso_seconds("2026-11-01T12:00:00.999Z"), Some(1_793_534_400));
        assert_eq!(
            iso_seconds("2026-11-01T13:00:00+01:00"),
            Some(1_793_534_400)
        );
        assert_eq!(
            iso_seconds("2026-11-01T11:30:00-00:30"),
            Some(1_793_534_400)
        );
        assert_eq!(iso_seconds("2000-03-01T00:00:00Z"), Some(951_868_800));
        for bad in [
            "",
            "2026-11-01",
            "2026-11-01T12:00:00",
            "2026-13-01T12:00:00Z",
            "2026-11-01T12:00:00Zx",
            "2026-11-01T12:00:00+0100",
            "soon",
        ] {
            assert_eq!(iso_seconds(bad), None, "{bad}");
        }
    }

    #[test]
    fn remotes_read_as_host_owner_and_name() {
        let r = |u: &str| parse_remote(u).map(|(h, o, n)| format!("{h} {o} {n}"));
        assert_eq!(
            r("https://github.com/owner/project.git").as_deref(),
            Some("github.com owner project")
        );
        assert_eq!(
            r("https://user@example.com:8443/owner/project/").as_deref(),
            Some("example.com owner project")
        );
        assert_eq!(
            r("git@github.com:owner/project.git").as_deref(),
            Some("github.com owner project")
        );
        assert_eq!(
            r("ssh://git@example.com:22/group/sub/project.git").as_deref(),
            Some("example.com group/sub project")
        );
        for bad in [
            "",
            "C:\\work\\project",
            "/srv/git/project.git",
            "file:///srv/git/o/p.git",
            "https://example.com/project",
        ] {
            assert_eq!(r(bad), None, "{bad}");
        }
    }

    #[test]
    fn nothing_is_composed_before_the_session_is_named() {
        assert_eq!(compose(&ModSession::default(), 0), None);
        let s = ModSession {
            id: Some("s".into()),
            ..ModSession::default()
        };
        assert_eq!(compose(&s, 0), Some(json!({ "session_id": "s" })));
    }

    #[test]
    fn the_effort_is_the_one_at_the_start_until_a_request_tells_it() {
        let mut s = ModSession {
            id: Some("s".into()),
            model: Some("claude-opus-5-5".into()),
            ..ModSession::default()
        };
        let mut told = |line: &str| {
            s.apply(&ShimLine::decode(line).unwrap());
            compose(&s, 0).unwrap()["effort"].clone()
        };
        let saved = r#"{"type":"savedEfforts","sources":[
            {"source":"local","level":7,"models":null},
            {"source":"user","level":"high","models":{"claude-opus-5-5":"low"}}]}"#;
        assert_eq!(told(saved), json!({ "start": "low" }));
        let env = r#"{"type":"env","env":{"CLAUDE_CODE_EFFORT_LEVEL":"max"}}"#;
        assert_eq!(told(env), json!({ "start": "max" }));
        let step = r#"{"type":"effort","level":"high"}"#;
        assert_eq!(told(step), json!({ "level": "high" }));
    }

    #[test]
    fn a_window_without_a_reading_or_of_another_kind_is_left_out() {
        let s = ModSession {
            id: Some("s".into()),
            usage: Some(json!({
                "startedAt": 1000,
                "context": { "window": 200000 },
                "rateLimits": [
                    { "kind": "spend_limit", "percentUsed": 5 },
                    { "kind": "five_hour" },
                    { "kind": "seven_day", "percentUsed": 7, "resetsAt": "later" },
                ],
            })),
            ..ModSession::default()
        };
        let p = compose(&s, 500).unwrap();
        assert_eq!(
            p["context_window"],
            json!({ "context_window_size": 200000 })
        );
        assert_eq!(
            p["rate_limits"],
            json!({ "seven_day": { "used_percentage": 7 } })
        );
        assert_eq!(p["cost"], json!({ "total_duration_ms": 0 }));
    }
}
