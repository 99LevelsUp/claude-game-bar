//! The daemon's request and answer: one JSON object each way, inside one framed IPC message.
//!
//! A request:
//!
//! ```json
//! {"v": 1, "kind": "render", "payload": "<the statusLine JSON, as text>",
//!  "env": {"COLUMNS": "120", "GAMEBAR_SKIN": "doom"}, "cwd": "/home/a/project"}
//! ```
//!
//! - `v` is the protocol version, [`VERSION`]. A daemon answers any other version with one error
//!   answer and goes on serving.
//! - `kind` says what is asked. `render` draws the session; `status` asks for the daemon's own
//!   state and carries nothing else. The kind leaves room for other exchanges, such as a frame
//!   stream held open.
//! - `payload` is the statusLine JSON Claude Code handed the tick, as the text it read, so no
//!   number is rounded on the way. It must be a JSON object.
//! - `env` holds the session's values of the forwarded variables
//!   ([`crate::host::FORWARDED_ENV`]); a forwarded name left out is unset for the render. Names
//!   outside that list are ignored.
//! - `cwd` is the tick's working directory, or null. The render does not read it.
//!
//! An answer is `{"v": 1, "frame": "<lines, each ending in a newline>"}`, or
//! `{"v": 1, "error": "<why>"}`, or for `status`
//! `{"v": 1, "status": {"pid": 123, "version": "4.0.0", "sessions": 2, "reaper": true}}`.

use std::collections::HashMap;

use serde_json::{Map, Value, json};

use crate::host::FORWARDED_ENV;

/// The protocol version this binary speaks.
pub const VERSION: u64 = 1;

/// What a request asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Render(RenderRequest),
    Status,
}

/// A session to draw.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RenderRequest {
    /// The statusLine JSON, as text.
    pub payload: String,
    /// The session's forwarded variables; [`Request::decode`] keeps no other name.
    pub env: HashMap<String, String>,
    /// The tick's working directory.
    pub cwd: Option<String>,
}

/// The daemon's own state, as a `status` request gets it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub pid: u32,
    pub version: String,
    /// The sessions it keeps render state for.
    pub sessions: usize,
    /// Whether its reaper runs.
    pub reaper: bool,
}

/// What the daemon answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Frame(String),
    Status(Status),
    Error(String),
}

impl Request {
    /// The request as it goes over the endpoint.
    pub fn encode(&self) -> Vec<u8> {
        let v = match self {
            Request::Render(r) => json!({
                "v": VERSION,
                "kind": "render",
                "payload": r.payload,
                "env": r.env,
                "cwd": r.cwd,
            }),
            Request::Status => json!({ "v": VERSION, "kind": "status" }),
        };
        v.to_string().into_bytes()
    }

    /// Reads a request; the error is the text of the error answer it gets.
    pub fn decode(bytes: &[u8]) -> Result<Request, String> {
        let v: Value =
            serde_json::from_slice(bytes).map_err(|e| format!("the request is not JSON: {e}"))?;
        let obj = v.as_object().ok_or("the request is not a JSON object")?;
        match obj.get("v").and_then(Value::as_u64) {
            Some(VERSION) => {}
            Some(other) => {
                return Err(format!(
                    "protocol version {other} is not spoken here; this daemon speaks {VERSION}"
                ));
            }
            None => return Err("the request names no protocol version".to_owned()),
        }
        match obj.get("kind").and_then(Value::as_str) {
            Some("render") => decode_render(obj).map(Request::Render),
            Some("status") => Ok(Request::Status),
            Some(other) => Err(format!("unknown request kind {other:?}")),
            None => Err("the request names no kind".to_owned()),
        }
    }
}

fn decode_render(obj: &Map<String, Value>) -> Result<RenderRequest, String> {
    let payload = obj
        .get("payload")
        .and_then(Value::as_str)
        .ok_or("a render request carries its payload as text")?
        .to_owned();
    let mut env = HashMap::new();
    match obj.get("env") {
        None | Some(Value::Null) => {}
        Some(Value::Object(map)) => {
            for (k, v) in map {
                let v = v
                    .as_str()
                    .ok_or_else(|| format!("the value of {k} is not text"))?;
                if FORWARDED_ENV.contains(&k.as_str()) {
                    env.insert(k.clone(), v.to_owned());
                }
            }
        }
        Some(_) => return Err("env is not a JSON object".to_owned()),
    }
    let cwd = match obj.get("cwd") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => return Err("cwd is not text".to_owned()),
    };
    Ok(RenderRequest { payload, env, cwd })
}

impl Answer {
    /// The answer as it goes over the endpoint.
    pub fn encode(&self) -> Vec<u8> {
        let v = match self {
            Answer::Frame(frame) => json!({ "v": VERSION, "frame": frame }),
            Answer::Error(error) => json!({ "v": VERSION, "error": error }),
            Answer::Status(s) => json!({
                "v": VERSION,
                "status": {
                    "pid": s.pid,
                    "version": s.version,
                    "sessions": s.sessions,
                    "reaper": s.reaper,
                },
            }),
        };
        v.to_string().into_bytes()
    }

    /// Reads an answer; the error says why it is not one.
    pub fn decode(bytes: &[u8]) -> Result<Answer, String> {
        let v: Value =
            serde_json::from_slice(bytes).map_err(|e| format!("the answer is not JSON: {e}"))?;
        if v.get("v").and_then(Value::as_u64) != Some(VERSION) {
            return Err("the answer is of another protocol version".to_owned());
        }
        if let Some(frame) = v.get("frame").and_then(Value::as_str) {
            return Ok(Answer::Frame(frame.to_owned()));
        }
        if let Some(error) = v.get("error").and_then(Value::as_str) {
            return Ok(Answer::Error(error.to_owned()));
        }
        let s = v.get("status").ok_or("the answer carries nothing")?;
        let num = |k: &str| s.get(k).and_then(Value::as_u64);
        Ok(Answer::Status(Status {
            pid: num("pid")
                .and_then(|p| u32::try_from(p).ok())
                .ok_or("no pid")?,
            version: s
                .get("version")
                .and_then(Value::as_str)
                .ok_or("no version")?
                .to_owned(),
            sessions: num("sessions")
                .and_then(|n| usize::try_from(n).ok())
                .ok_or("no session count")?,
            reaper: s
                .get("reaper")
                .and_then(Value::as_bool)
                .ok_or("no reaper flag")?,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_render_request_round_trips() {
        let r = Request::Render(RenderRequest {
            payload: r#"{"session_id":"a","n":1.10}"#.to_owned(),
            env: [("COLUMNS".to_owned(), "80".to_owned())].into(),
            cwd: Some("/x".to_owned()),
        });
        assert_eq!(Request::decode(&r.encode()).unwrap(), r);
        let with_other =
            br#"{"v":1,"kind":"render","payload":"{}","env":{"COLUMNS":"80","PATH":"/x"}}"#;
        match Request::decode(with_other).unwrap() {
            Request::Render(r) => assert_eq!(r.env, [("COLUMNS".into(), "80".into())].into()),
            other => panic!("{other:?}"),
        }
        assert_eq!(
            Request::decode(&Request::Status.encode()).unwrap(),
            Request::Status
        );
    }

    #[test]
    fn every_answer_round_trips() {
        for a in [
            Answer::Frame("a\nb\n".to_owned()),
            Answer::Error("no".to_owned()),
            Answer::Status(Status {
                pid: 7,
                version: "4.0.0".to_owned(),
                sessions: 2,
                reaper: false,
            }),
        ] {
            assert_eq!(Answer::decode(&a.encode()).unwrap(), a);
        }
    }

    #[test]
    fn a_bad_request_says_why() {
        let err = Request::decode(br#"{"v":2,"kind":"render","payload":"{}"}"#).unwrap_err();
        assert!(err.contains("version 2"), "{err}");
        assert!(Request::decode(br#"{"kind":"render"}"#).is_err());
        assert!(Request::decode(br#"{"v":1,"kind":"stream"}"#).is_err());
        assert!(Request::decode(br#"{"v":1,"kind":"render"}"#).is_err());
        assert!(
            Request::decode(br#"{"v":1,"kind":"render","payload":"{}","env":{"A":1}}"#).is_err()
        );
        assert!(Request::decode(b"[1]").is_err());
        assert!(Request::decode(b"not json").is_err());
    }
}
