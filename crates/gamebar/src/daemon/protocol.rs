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
//!   state and carries nothing else; `stream` opens a frame stream held open (below).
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
//!
//! # The frame stream
//!
//! A stream is opened with the size of the surface it draws on:
//!
//! ```json
//! {"v": 1, "kind": "stream", "payload": "<the statusLine JSON>", "env": {"GAMEBAR_SKIN": "doom"},
//!  "cwd": null, "columns": 116, "rows": 5}
//! ```
//!
//! The session is the payload's `session_id`, which must be text. `columns` is the width the bar
//! may fill and `rows` the most rows it may take; the daemon sets the render's `COLUMNS`,
//! `GAMEBAR_INDENT` and `GAMEBAR_MAX_ROWS` from them over whatever `env` says, keeping the
//! lower row budget when `env` sets one of its own. The connection then stays open. The client
//! sends updates, each field optional and each one present replacing the one held:
//!
//! ```json
//! {"v": 1, "kind": "update", "payload": "<...>", "env": {}, "cwd": "/x", "columns": 80, "rows": 3}
//! ```
//!
//! and the daemon sends frames, each with the size it was drawn for and the surfaces the
//! session's skin draws on (null when no skin can be drawn, and in the empty frame of `rows` 0):
//!
//! ```json
//! {"v": 1, "kind": "frame", "frame": "<lines>", "columns": 80, "rows": 3,
//!  "placements": [{"surface": "under_prompt_mod", "node": "hud", "path": "hud", "max_fps": null}]}
//! ```
//!
//! or `{"v": 1, "kind": "error", "error": "<why>"}` when a render fails. A frame goes out only when
//! its bytes or its size differ from the last one sent; at `rows` 0 the frame is empty and nothing
//! is drawn. A message that cannot be read gets an error and closes the stream.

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
    Stream(StreamOpen),
}

/// A stream to open: the session to draw and the size of the surface it draws on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StreamOpen {
    /// The statusLine JSON, as text; its `session_id` names the session.
    pub payload: String,
    /// The session's forwarded variables.
    pub env: HashMap<String, String>,
    pub cwd: Option<String>,
    /// The columns the bar may fill.
    pub columns: u32,
    /// The most rows the bar may take; 0 draws nothing.
    pub rows: u32,
}

/// What changed on a stream's side; a field left out keeps what the stream holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StreamUpdate {
    pub payload: Option<String>,
    /// The forwarded variables, all of them: a name left out is unset.
    pub env: Option<HashMap<String, String>>,
    pub cwd: Option<Option<String>>,
    pub columns: Option<u32>,
    pub rows: Option<u32>,
}

/// A surface the session's skin draws on and the node it draws there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlacementInfo {
    /// The surface's key (`under_prompt_mod`, `under_prompt_command`, `above_prompt`, `pane`,
    /// `underlay`).
    pub surface: String,
    pub node: String,
    pub path: String,
    pub max_fps: Option<u32>,
}

/// A frame on a stream, with the size it was drawn for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamFrame {
    /// The lines, each ending in a newline.
    pub frame: String,
    pub columns: u32,
    pub rows: u32,
    /// The surfaces of the skin drawn; None when no skin can be drawn, or nothing was (`rows` 0).
    pub placements: Option<Vec<PlacementInfo>>,
}

/// What the daemon sends on a stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StreamMessage {
    Frame(StreamFrame),
    Error(String),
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
            Request::Stream(s) => json!({
                "v": VERSION,
                "kind": "stream",
                "payload": s.payload,
                "env": s.env,
                "cwd": s.cwd,
                "columns": s.columns,
                "rows": s.rows,
            }),
        };
        v.to_string().into_bytes()
    }

    /// Reads a request; the error is the text of the error answer it gets.
    pub fn decode(bytes: &[u8]) -> Result<Request, String> {
        let obj = versioned(bytes, "request")?;
        match obj.get("kind").and_then(Value::as_str) {
            Some("render") => decode_render(&obj).map(Request::Render),
            Some("status") => Ok(Request::Status),
            Some("stream") => decode_stream(&obj).map(Request::Stream),
            Some(other) => Err(format!("unknown request kind {other:?}")),
            None => Err("the request names no kind".to_owned()),
        }
    }
}

/// A message's JSON object, once its protocol version is this binary's.
fn versioned(bytes: &[u8], what: &str) -> Result<Map<String, Value>, String> {
    let v: Value =
        serde_json::from_slice(bytes).map_err(|e| format!("the {what} is not JSON: {e}"))?;
    let Value::Object(obj) = v else {
        return Err(format!("the {what} is not a JSON object"));
    };
    match obj.get("v").and_then(Value::as_u64) {
        Some(VERSION) => Ok(obj),
        Some(other) => Err(format!(
            "protocol version {other} is not spoken here; this daemon speaks {VERSION}"
        )),
        None => Err(format!("the {what} names no protocol version")),
    }
}

fn decode_render(obj: &Map<String, Value>) -> Result<RenderRequest, String> {
    let payload = obj
        .get("payload")
        .and_then(Value::as_str)
        .ok_or("a render request carries its payload as text")?
        .to_owned();
    let env = decode_env(obj.get("env"))?.unwrap_or_default();
    let cwd = decode_cwd(obj.get("cwd"))?.flatten();
    Ok(RenderRequest { payload, env, cwd })
}

/// The forwarded variables of an `env` field; other names are dropped. None when it is left out.
fn decode_env(v: Option<&Value>) -> Result<Option<HashMap<String, String>>, String> {
    let map = match v {
        None => return Ok(None),
        Some(Value::Null) => return Ok(Some(HashMap::new())),
        Some(Value::Object(map)) => map,
        Some(_) => return Err("env is not a JSON object".to_owned()),
    };
    let mut env = HashMap::new();
    for (k, v) in map {
        let v = v
            .as_str()
            .ok_or_else(|| format!("the value of {k} is not text"))?;
        if FORWARDED_ENV.contains(&k.as_str()) {
            env.insert(k.clone(), v.to_owned());
        }
    }
    Ok(Some(env))
}

/// A `cwd` field: None when it is left out, `Some(None)` when it is null.
fn decode_cwd(v: Option<&Value>) -> Result<Option<Option<String>>, String> {
    match v {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(s)) => Ok(Some(Some(s.clone()))),
        Some(_) => Err("cwd is not text".to_owned()),
    }
}

/// A size field: a whole number that fits 32 bits. None when it is left out.
fn decode_size(obj: &Map<String, Value>, key: &str) -> Result<Option<u32>, String> {
    match obj.get(key) {
        None => Ok(None),
        Some(v) => v
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .map(Some)
            .ok_or_else(|| format!("{key} is not a whole number")),
    }
}

/// A payload field: text holding a JSON object whose `session_id` is text. None when it is left
/// out.
fn decode_payload(obj: &Map<String, Value>) -> Result<Option<String>, String> {
    let Some(v) = obj.get("payload") else {
        return Ok(None);
    };
    let text = v.as_str().ok_or("the payload is not text")?;
    session_of(text)?;
    Ok(Some(text.to_owned()))
}

/// The session a stream's payload names: its `session_id`, which must be text.
pub fn session_of(payload: &str) -> Result<String, String> {
    let v: Value =
        serde_json::from_str(payload).map_err(|_| "the payload is not a JSON object".to_owned())?;
    let obj = v.as_object().ok_or("the payload is not a JSON object")?;
    obj.get("session_id")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| "the payload's session_id is not text".to_owned())
}

fn decode_stream(obj: &Map<String, Value>) -> Result<StreamOpen, String> {
    let payload = decode_payload(obj)?.ok_or("a stream is opened with its payload")?;
    let columns = decode_size(obj, "columns")?.ok_or("a stream is opened with its columns")?;
    let rows = decode_size(obj, "rows")?.ok_or("a stream is opened with its rows")?;
    Ok(StreamOpen {
        payload,
        env: decode_env(obj.get("env"))?.unwrap_or_default(),
        cwd: decode_cwd(obj.get("cwd"))?.flatten(),
        columns,
        rows,
    })
}

impl StreamUpdate {
    /// The update as it goes over the endpoint.
    pub fn encode(&self) -> Vec<u8> {
        let mut obj = Map::new();
        obj.insert("v".into(), json!(VERSION));
        obj.insert("kind".into(), json!("update"));
        if let Some(p) = &self.payload {
            obj.insert("payload".into(), json!(p));
        }
        if let Some(env) = &self.env {
            obj.insert("env".into(), json!(env));
        }
        if let Some(cwd) = &self.cwd {
            obj.insert("cwd".into(), json!(cwd));
        }
        if let Some(c) = self.columns {
            obj.insert("columns".into(), json!(c));
        }
        if let Some(r) = self.rows {
            obj.insert("rows".into(), json!(r));
        }
        Value::Object(obj).to_string().into_bytes()
    }

    /// Reads an update; the error says why it is not one.
    pub fn decode(bytes: &[u8]) -> Result<StreamUpdate, String> {
        let obj = versioned(bytes, "update")?;
        match obj.get("kind").and_then(Value::as_str) {
            Some("update") => {}
            Some(other) => return Err(format!("{other:?} is not a message of an open stream")),
            None => return Err("the update names no kind".to_owned()),
        }
        Ok(StreamUpdate {
            payload: decode_payload(&obj)?,
            env: decode_env(obj.get("env"))?,
            cwd: decode_cwd(obj.get("cwd"))?,
            columns: decode_size(&obj, "columns")?,
            rows: decode_size(&obj, "rows")?,
        })
    }
}

impl StreamMessage {
    /// The message as it goes over the endpoint.
    pub fn encode(&self) -> Vec<u8> {
        let v = match self {
            StreamMessage::Frame(f) => json!({
                "v": VERSION,
                "kind": "frame",
                "frame": f.frame,
                "columns": f.columns,
                "rows": f.rows,
                "placements": f.placements.as_ref().map(|list| {
                    list.iter()
                        .map(|p| json!({
                            "surface": p.surface,
                            "node": p.node,
                            "path": p.path,
                            "max_fps": p.max_fps,
                        }))
                        .collect::<Vec<_>>()
                }),
            }),
            StreamMessage::Error(e) => json!({ "v": VERSION, "kind": "error", "error": e }),
        };
        v.to_string().into_bytes()
    }

    /// Reads a stream message; the error says why it is not one.
    pub fn decode(bytes: &[u8]) -> Result<StreamMessage, String> {
        let obj = versioned(bytes, "message")?;
        let text = |k: &str| {
            obj.get(k)
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| format!("no {k}"))
        };
        match obj.get("kind").and_then(Value::as_str) {
            // A stream request the daemon cannot read is answered as any request is, with an
            // error that names no kind.
            Some("error") | None if obj.contains_key("error") => {
                Ok(StreamMessage::Error(text("error")?))
            }
            Some("frame") => {
                let size = |k: &str| decode_size(&obj, k)?.ok_or_else(|| format!("no {k}"));
                let placements = match obj.get("placements") {
                    None | Some(Value::Null) => None,
                    Some(Value::Array(list)) => Some(
                        list.iter()
                            .map(decode_placement)
                            .collect::<Result<Vec<_>, _>>()?,
                    ),
                    Some(_) => return Err("placements is not a list".to_owned()),
                };
                Ok(StreamMessage::Frame(StreamFrame {
                    frame: text("frame")?,
                    columns: size("columns")?,
                    rows: size("rows")?,
                    placements,
                }))
            }
            _ => Err("the message is neither a frame nor an error".to_owned()),
        }
    }
}

fn decode_placement(v: &Value) -> Result<PlacementInfo, String> {
    let text = |k: &str| {
        v.get(k)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| format!("a placement has no {k}"))
    };
    let max_fps = match v.get("max_fps") {
        None | Some(Value::Null) => None,
        Some(n) => Some(
            n.as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or("max_fps is not a whole number")?,
        ),
    };
    Ok(PlacementInfo {
        surface: text("surface")?,
        node: text("node")?,
        path: text("path")?,
        max_fps,
    })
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
    fn the_stream_messages_round_trip() {
        let open = Request::Stream(StreamOpen {
            payload: r#"{"session_id":"s","n":1.10}"#.to_owned(),
            env: [("GAMEBAR_SKIN".to_owned(), "doom".to_owned())].into(),
            cwd: None,
            columns: 116,
            rows: 5,
        });
        assert_eq!(Request::decode(&open.encode()).unwrap(), open);
        for u in [
            StreamUpdate::default(),
            StreamUpdate {
                payload: Some(r#"{"session_id":"t"}"#.to_owned()),
                env: Some(HashMap::new()),
                cwd: Some(None),
                columns: Some(80),
                rows: Some(0),
            },
            StreamUpdate {
                cwd: Some(Some("/x".to_owned())),
                ..StreamUpdate::default()
            },
        ] {
            assert_eq!(StreamUpdate::decode(&u.encode()).unwrap(), u);
        }
        for m in [
            StreamMessage::Error("no".to_owned()),
            StreamMessage::Frame(StreamFrame {
                frame: "a\n".to_owned(),
                columns: 80,
                rows: 3,
                placements: None,
            }),
            StreamMessage::Frame(StreamFrame {
                frame: String::new(),
                columns: 1,
                rows: 0,
                placements: Some(vec![PlacementInfo {
                    surface: "pane".to_owned(),
                    node: "p".to_owned(),
                    path: "hud/p".to_owned(),
                    max_fps: Some(30),
                }]),
            }),
        ] {
            assert_eq!(StreamMessage::decode(&m.encode()).unwrap(), m);
        }
        // A one-shot frame is not taken for a stream message; a one-shot error, which answers a
        // stream request that cannot be read, is.
        assert!(StreamMessage::decode(&Answer::Frame("a\n".to_owned()).encode()).is_err());
        assert_eq!(
            StreamMessage::decode(&Answer::Error("no".to_owned()).encode()).unwrap(),
            StreamMessage::Error("no".to_owned())
        );
    }

    #[test]
    fn a_bad_stream_message_says_why() {
        let open = |extra: &str| {
            Request::decode(
                format!(r#"{{"v":1,"kind":"stream","payload":"{{\"session_id\":\"s\"}}"{extra}}}"#)
                    .as_bytes(),
            )
        };
        assert!(open(r#","columns":80,"rows":3"#).is_ok());
        assert!(open(r#","columns":80"#).is_err());
        assert!(open(r#","columns":-1,"rows":3"#).is_err());
        assert!(open(r#","columns":80,"rows":2.5"#).is_err());
        let no_session = r#"{"v":1,"kind":"stream","payload":"{}","columns":80,"rows":3}"#;
        assert!(Request::decode(no_session.as_bytes()).is_err());
        let not_object = r#"{"v":1,"kind":"stream","payload":"[1]","columns":80,"rows":3}"#;
        assert!(Request::decode(not_object.as_bytes()).is_err());
        assert!(StreamUpdate::decode(br#"{"v":1,"kind":"render","payload":"{}"}"#).is_err());
        assert!(StreamUpdate::decode(br#"{"v":2,"kind":"update"}"#).is_err());
        assert!(StreamUpdate::decode(br#"{"v":1,"kind":"update","rows":"3"}"#).is_err());
        assert!(StreamUpdate::decode(b"not json").is_err());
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
