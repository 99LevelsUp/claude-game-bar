//! The lines between the mod's shim and the bar process: one JSON object per line each way, on
//! the process's stdin and stdout. Every line names its `type`; the first line each way is `hello`,
//! which names the protocol version ([`PROTOCOL`]). A line of a type this side does not know is
//! ignored, so a later version can add types; a change that an older peer would misread takes a
//! new protocol version.
//!
//! The shim sends:
//!
//! ```json
//! {"type": "hello", "protocol": 1, "version": "0.1.0", "hangs": 0, "development": true}
//! {"type": "site", "columns": 116, "maxRows": 5}
//! {"type": "session", "id": "<id>", "cwd": "/w/p", "transcriptPath": "/t.jsonl",
//!  "model": "Opus 5.5", "repo": {"root": "/w/p", "remote": "git@host:o/p.git", "internal": false, "name": null}}
//! {"type": "usage", "usage": {"startedAt": 1793500000000, "context": {"tokens": 1, "window": 1000000, "percent": 61},
//!  "rateLimits": [{"kind": "five_hour", "percentUsed": 47, "resetsAt": "2026-11-01T12:00:00Z"}],
//!  "cost": {"usd": 3.27}}}
//! {"type": "env", "env": {"GAMEBAR_SKIN": "doom", "GAMEBAR_GLYPHS": null}}
//! {"type": "effort", "level": "high"}
//! {"type": "savedEfforts", "sources": [{"source": "user", "level": "high", "models": {"claude-opus-5-5": "low"}}]}
//! {"type": "outputStyle", "name": "default"}
//! {"type": "event", "name": "PreToolUse", "ev": {"tool_name": "Edit", "agent_id": "a1"}}
//! {"type": "command", "id": 1, "args": "skin use doom"}
//! ```
//!
//! Each field of `session` is optional, and one that is present replaces the one held (`repo`
//! may be null). `usage` is `$.session.usage()` as the mod gets it, whole. In `env` a null value
//! unsets the variable; names outside the forwarded list are dropped. `effort` and `outputStyle`
//! take null to clear. `savedEfforts` is what the settings say of the effort, the source that goes
//! first at the front ([`super::effort`]). `event` is a Claude Code hook event, its input as the mod projects it
//! (`tool_name`, `tool_input` and the ids); the process keeps only what the fold reads.
//! `command` is what the user wrote after `/game-bar`, with a number that the answer has too.
//!
//! The bar process sends:
//!
//! ```json
//! {"type": "hello", "protocol": 1, "version": "4.0.0"}
//! {"type": "frame", "text": "<lines>", "columns": 116, "rows": 5}
//! {"type": "keepalive", "stuck_ms": 0}
//! {"type": "notice", "text": "<why the bar cannot be drawn>"}
//! {"type": "warning", "text": "<something the user should know>"}
//! {"type": "error", "text": "<what went wrong>"}
//! {"type": "restart", "path": "<the binary of the version the mod wants>"}
//! {"type": "chosen"}
//! {"type": "reply", "id": 1, "text": "<the answer to that command>", "hasWindow": false}
//! {"type": "window", "window": {"tab": "<name>", "tabs": [], "notes": [], "rows": []}}
//! {"type": "result", "text": "<what came of a command that took longer>"}
//! ```
//!
//! A keepalive says for how long the render in progress has been running, 0 when none is: a mod
//! takes a process whose render does not end for a silent one. A frame carries the size it was
//! drawn for. `restart` says that the wanted version is installed, and where; the mod does not take
//! the path from here. The process ends right after it. `chosen` says that another skin is drawn from now on, or the same one anew, so the hangs
//! that were counted no longer count. `window` says what the settings window shows
//! ([`super::window`]), at the start and whenever it changes. With `hasWindow` a `reply` is what the
//! window shows, in words for where there is none.
//!
//! The shim's `hello` names the plugin's version, the version it wants, and says how often this
//! session's process was ended because a render did not end. It names no version when the one it
//! wants cannot run, and says so when the binary is a development build.

use std::collections::HashMap;

use serde_json::{Map, Value, json};

use super::effort::Saved;
use super::render::DrawnFrame;
use super::window::Window;
use crate::host::FORWARDED_ENV;

/// The protocol version this process speaks.
pub const PROTOCOL: u64 = 1;

/// The longest line the process reads; a longer one is an error.
pub const MAX_LINE: usize = 1 << 20;

/// What the shim tells the process in one line.
#[derive(Clone, Debug, PartialEq)]
pub enum ShimLine {
    Hello {
        protocol: u64,
        /// The plugin's version, the version of the binary it wants.
        version: Option<String>,
        /// How often a render of this session hung.
        hangs: u32,
        /// Whether the user named this binary as a build of their own.
        development: bool,
    },
    /// The status line's site: its width and the rows an answer may take.
    Site {
        columns: u32,
        max_rows: u32,
    },
    Session(SessionLine),
    /// `$.session.usage()`, as the mod got it.
    Usage(Value),
    /// The forwarded variables the mod sees; None unsets one.
    Env(HashMap<String, Option<String>>),
    Effort(Option<String>),
    SavedEfforts(Vec<Saved>),
    OutputStyle(Option<String>),
    /// A hook event: its name and its input.
    Event {
        name: String,
        ev: Value,
    },
    /// What the user wrote after `/game-bar`.
    Command {
        id: u32,
        args: String,
    },
    /// A line of a type this process does not know.
    Unknown(String),
}

/// What the shim knows of the session; a field left out keeps what the process holds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionLine {
    pub id: Option<String>,
    pub cwd: Option<String>,
    pub transcript_path: Option<String>,
    pub model: Option<String>,
    /// The repository's `origin` remote: `Some(None)` when the session has no repository or the
    /// repository no remote.
    pub remote: Option<Option<String>>,
}

impl ShimLine {
    /// Reads one line; the error says why it is not a line of the shim.
    pub fn decode(line: &str) -> Result<ShimLine, String> {
        let v: Value =
            serde_json::from_str(line).map_err(|e| format!("the line is not JSON: {e}"))?;
        let Value::Object(obj) = v else {
            return Err("the line is not a JSON object".to_owned());
        };
        let kind = obj
            .get("type")
            .and_then(Value::as_str)
            .ok_or("the line names no type")?;
        match kind {
            "hello" => Ok(ShimLine::Hello {
                protocol: obj
                    .get("protocol")
                    .and_then(Value::as_u64)
                    .ok_or("hello names no protocol version")?,
                version: optional_text(&obj, "version")?,
                hangs: match obj.get("hangs") {
                    None => 0,
                    Some(_) => size(&obj, "hangs")?,
                },
                development: obj.get("development") == Some(&Value::Bool(true)),
            }),
            "site" => Ok(ShimLine::Site {
                columns: size(&obj, "columns")?,
                max_rows: size(&obj, "maxRows")?,
            }),
            "session" => decode_session(&obj).map(ShimLine::Session),
            "usage" => match obj.get("usage") {
                Some(u @ Value::Object(_)) => Ok(ShimLine::Usage(u.clone())),
                _ => Err("usage is not a JSON object".to_owned()),
            },
            "env" => decode_env(obj.get("env")).map(ShimLine::Env),
            "effort" => optional_text(&obj, "level").map(ShimLine::Effort),
            "savedEfforts" => Ok(ShimLine::SavedEfforts(decode_saved(obj.get("sources")))),
            "outputStyle" => optional_text(&obj, "name").map(ShimLine::OutputStyle),
            "event" => decode_event(&obj),
            "command" => Ok(ShimLine::Command {
                id: size(&obj, "id")?,
                args: text_field(&obj, "args")?.unwrap_or_default(),
            }),
            other => Ok(ShimLine::Unknown(other.to_owned())),
        }
    }
}

/// A size: a whole number that fits 32 bits.
fn size(obj: &Map<String, Value>, key: &str) -> Result<u32, String> {
    obj.get(key)
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| format!("{key} is not a whole number"))
}

/// A field that is text or null; null and a missing field both read as None.
fn optional_text(obj: &Map<String, Value>, key: &str) -> Result<Option<String>, String> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(format!("{key} is not text")),
    }
}

/// A field that, when present, is text.
fn text_field(obj: &Map<String, Value>, key: &str) -> Result<Option<String>, String> {
    match obj.get(key) {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(format!("{key} is not text")),
    }
}

fn decode_session(obj: &Map<String, Value>) -> Result<SessionLine, String> {
    let remote = match obj.get("repo") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::Object(repo)) => Some(optional_text(repo, "remote")?),
        Some(_) => return Err("repo is not a JSON object".to_owned()),
    };
    Ok(SessionLine {
        id: text_field(obj, "id")?,
        cwd: text_field(obj, "cwd")?,
        transcript_path: text_field(obj, "transcriptPath")?,
        model: text_field(obj, "model")?,
        remote,
    })
}

/// What is not a level in the user's settings is left out, not an error of the mod.
fn decode_saved(sources: Option<&Value>) -> Vec<Saved> {
    let sources = sources.and_then(Value::as_array).into_iter().flatten();
    let saved = sources.map(|one| {
        let models = one["models"].as_object().into_iter().flatten();
        let models = models.filter_map(|(m, level)| Some((m.clone(), level.as_str()?.to_owned())));
        Saved {
            source: one["source"].as_str().unwrap_or_default().to_owned(),
            level: one["level"].as_str().map(str::to_owned),
            models: models.collect(),
        }
    });
    saved.collect()
}

fn decode_event(obj: &Map<String, Value>) -> Result<ShimLine, String> {
    let name = match obj.get("name") {
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        _ => return Err("the event names no event".to_owned()),
    };
    let ev = match obj.get("ev") {
        None | Some(Value::Null) => Value::Object(Map::new()),
        Some(v @ Value::Object(_)) => v.clone(),
        Some(_) => return Err("the event's input is not a JSON object".to_owned()),
    };
    Ok(ShimLine::Event { name, ev })
}

fn decode_env(v: Option<&Value>) -> Result<HashMap<String, Option<String>>, String> {
    let Some(Value::Object(map)) = v else {
        return Err("env is not a JSON object".to_owned());
    };
    let mut env = HashMap::new();
    for (k, v) in map {
        let v = match v {
            Value::Null => None,
            Value::String(s) => Some(s.clone()),
            _ => return Err(format!("the value of {k} is neither text nor null")),
        };
        if FORWARDED_ENV.contains(&k.as_str()) {
            env.insert(k.clone(), v);
        }
    }
    Ok(env)
}

/// What the process tells the shim in one line.
#[derive(Clone, Debug, PartialEq)]
pub enum BarLine<'a> {
    Hello,
    Frame(&'a DrawnFrame),
    /// For how long the render in progress has been running, in milliseconds; 0 when none is.
    Keepalive {
        stuck_ms: u64,
    },
    Notice(&'a str),
    Warning(&'a str),
    Error(&'a str),
    Restart(&'a str),
    /// Another skin is drawn from now on, or the same one anew.
    Chosen,
    /// The answer to the command `id`.
    Reply {
        id: u32,
        text: &'a str,
        /// Whether the settings window shows the same.
        has_window: bool,
    },
    /// What the settings window shows from now on.
    Window(&'a Window),
    /// What came of a command that was answered before it was done.
    Result(&'a str),
}

impl BarLine<'_> {
    /// The line, without its newline. JSON escapes every newline inside it.
    pub fn encode(&self) -> String {
        let v = match self {
            BarLine::Hello => json!({
                "type": "hello",
                "protocol": PROTOCOL,
                "version": crate::VERSION,
            }),
            BarLine::Frame(f) => json!({
                "type": "frame",
                "text": f.frame,
                "columns": f.columns,
                "rows": f.rows,
            }),
            BarLine::Keepalive { stuck_ms } => {
                json!({ "type": "keepalive", "stuck_ms": stuck_ms })
            }
            BarLine::Notice(t) => json!({ "type": "notice", "text": t }),
            BarLine::Warning(t) => json!({ "type": "warning", "text": t }),
            BarLine::Error(t) => json!({ "type": "error", "text": t }),
            BarLine::Restart(path) => json!({ "type": "restart", "path": path }),
            BarLine::Chosen => json!({ "type": "chosen" }),
            BarLine::Reply {
                id,
                text,
                has_window,
            } => json!({
                "type": "reply",
                "id": id,
                "text": text,
                "hasWindow": has_window,
            }),
            BarLine::Window(window) => json!({ "type": "window", "window": window.json() }),
            BarLine::Result(t) => json!({ "type": "result", "text": t }),
        };
        v.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shim_line_reads() {
        assert_eq!(
            ShimLine::decode(r#"{"type":"hello","protocol":1,"version":"x"}"#).unwrap(),
            ShimLine::Hello {
                protocol: 1,
                version: Some("x".into()),
                hangs: 0,
                development: false
            }
        );
        let again = ShimLine::decode(r#"{"type":"hello","protocol":1,"hangs":2}"#).unwrap();
        assert!(matches!(again, ShimLine::Hello { hangs: 2, .. }));
        let build = ShimLine::decode(r#"{"type":"hello","protocol":1,"development":true}"#);
        let is_build = |l| matches!(l, ShimLine::Hello { development, .. } if development);
        assert!(is_build(build.unwrap()));
        assert_eq!(
            ShimLine::decode(r#"{"type":"site","columns":80,"maxRows":3}"#).unwrap(),
            ShimLine::Site {
                columns: 80,
                max_rows: 3
            }
        );
        let s = ShimLine::decode(
            r#"{"type":"session","id":"s","model":"Opus","repo":{"remote":"git@h:o/n.git"}}"#,
        )
        .unwrap();
        assert_eq!(
            s,
            ShimLine::Session(SessionLine {
                id: Some("s".into()),
                model: Some("Opus".into()),
                remote: Some(Some("git@h:o/n.git".into())),
                ..SessionLine::default()
            })
        );
        let no_repo = ShimLine::decode(r#"{"type":"session","repo":null}"#).unwrap();
        assert_eq!(
            no_repo,
            ShimLine::Session(SessionLine {
                remote: Some(None),
                ..SessionLine::default()
            })
        );
        let env = ShimLine::decode(
            r#"{"type":"env","env":{"GAMEBAR_SKIN":"doom","GAMEBAR_GLYPHS":null,"GAMEBAR_THEME":"x","PATH":"/x"}}"#,
        )
        .unwrap();
        assert_eq!(
            env,
            ShimLine::Env(
                [
                    ("GAMEBAR_SKIN".to_owned(), Some("doom".to_owned())),
                    ("GAMEBAR_GLYPHS".to_owned(), None)
                ]
                .into()
            ),
            "a name that is no per-session setting is dropped"
        );
        assert_eq!(
            ShimLine::decode(r#"{"type":"effort","level":null}"#).unwrap(),
            ShimLine::Effort(None)
        );
        assert_eq!(
            ShimLine::decode(r#"{"type":"surfaces","open":[]}"#).unwrap(),
            ShimLine::Unknown("surfaces".into())
        );
        assert_eq!(
            ShimLine::decode(r#"{"type":"command","id":7,"args":"skin list"}"#).unwrap(),
            ShimLine::Command {
                id: 7,
                args: "skin list".into()
            }
        );
        assert_eq!(
            ShimLine::decode(r#"{"type":"event","name":"Stop"}"#).unwrap(),
            ShimLine::Event {
                name: "Stop".into(),
                ev: json!({})
            }
        );
    }

    #[test]
    fn a_bad_shim_line_says_why() {
        for (bad, why) in [
            ("not json", "not JSON"),
            ("[1]", "not a JSON object"),
            (r#"{"protocol":1}"#, "names no type"),
            (r#"{"type":"hello"}"#, "no protocol"),
            (r#"{"type":"site","columns":-1,"maxRows":3}"#, "columns"),
            (r#"{"type":"site","columns":80}"#, "maxRows"),
            (r#"{"type":"session","id":7}"#, "id"),
            (r#"{"type":"usage","usage":[]}"#, "usage"),
            (r#"{"type":"env","env":{"GAMEBAR_SKIN":1}}"#, "GAMEBAR_SKIN"),
            (r#"{"type":"event","ev":{}}"#, "names no event"),
            (r#"{"type":"command","args":"skin list"}"#, "id"),
            (r#"{"type":"event","name":"Stop","ev":[]}"#, "input"),
        ] {
            let err = ShimLine::decode(bad).unwrap_err();
            assert!(err.contains(why), "{bad}: {err}");
        }
    }

    #[test]
    fn a_bar_line_is_one_line() {
        let f = DrawnFrame {
            frame: "a\nb\n".into(),
            columns: 80,
            rows: 2,
        };
        let line = BarLine::Frame(&f).encode();
        assert!(!line.contains('\n'));
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["text"], "a\nb\n");
        let hello: Value = serde_json::from_str(&BarLine::Hello.encode()).unwrap();
        assert_eq!(hello["protocol"], PROTOCOL);
    }
}
