//! Nothing that the user or Claude says, no input of a tool, no content of a file and no key reaches
//! a file of the bar's: a session is fed with marked text, and every file is read while the bar runs
//! and after its end.

use std::collections::BTreeSet;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use gamebar::bar::lines::PROTOCOL;
use serde_json::{Value, json};

/// It is in every text that must not be written.
const MARK: &str = "hush-7f3a";

/// The files under `dir`, whatever is in them.
fn files(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => files(&entry.path(), found),
            Ok(_) => found.push(entry.path()),
            Err(_) => {}
        }
    }
}

/// Reads every file under `dir`; notes the names in `seen`.
fn look(dir: &Path, seen: &mut BTreeSet<String>) {
    let mut found = Vec::new();
    files(dir, &mut found);
    for path in found {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        assert!(!name.contains(MARK), "{}", path.display());
        // One that is gone by now is looked for again soon.
        let Ok(bytes) = fs::read(&path) else { continue };
        let text = String::from_utf8_lossy(&bytes);
        assert!(!text.contains(MARK), "{}: {text}", path.display());
        seen.insert(name);
    }
}

/// The skin that uses every metric, as the user's own.
fn put_test_skin(user: &Path) {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skins/test");
    let to = user.join("skins/test");
    fs::create_dir_all(&to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
    }
}

fn event(name: &str, ev: Value) -> Value {
    json!({ "type": "event", "name": name, "ev": ev })
}

/// What a session says, with the mark in every place that holds text of the user, of Claude or of a
/// tool.
fn session() -> Vec<Value> {
    let secret = |what: &str| format!("{what} {MARK}");
    let tool = |name: &str, input: Value| {
        json!({
            "tool_name": name, "tool_input": input, "prompt": secret("prompt"),
            "tool_response": { "stdout": secret("out") }, "message": secret("message"),
        })
    };
    let write = json!({ "file_path": secret("/w/"), "content": secret("body") });
    let agent = json!({
        "subagent_type": "Explore", "description": secret("look at"), "prompt": secret("do"),
    });
    let task = json!({ "subject": secret("task"), "description": secret("why") });
    let one = json!({ "task_id": "1", "task_subject": secret("task"), "task_title": secret("t") });
    let in_five_hours = "2099-01-01T00:00:00Z";
    vec![
        json!({ "type": "hello", "protocol": PROTOCOL }),
        json!({ "type": "site", "columns": 120, "maxRows": 5 }),
        json!({
            "type": "session", "id": "s", "cwd": env!("CARGO_MANIFEST_DIR"), "model": "Opus 5.5",
        }),
        json!({ "type": "usage", "usage": {
            "context": { "tokens": 1000, "window": 1_000_000, "percent": 40 },
            "rateLimits": [{
                "kind": "five_hour", "percentUsed": 30, "resetsAt": in_five_hours,
            }],
            "cost": { "usd": 1.5 },
        }}),
        event("UserPromptSubmit", json!({ "prompt": secret("prompt") })),
        event("PreToolUse", tool("Write", write.clone())),
        event("PostToolUse", tool("Write", write)),
        event(
            "PreToolUse",
            tool("Bash", json!({ "command": secret("export KEY=") })),
        ),
        event(
            "PostToolUseFailure",
            tool("Bash", json!({ "command": secret("curl") })),
        ),
        event("PreToolUse", tool("Agent", agent)),
        event(
            "SubagentStart",
            json!({ "agent_id": "a1", "agent_type": "Explore", "prompt": secret("do") }),
        ),
        event("PreToolUse", tool("TaskCreate", task)),
        event("TaskCreated", one),
        event("Stop", json!({ "last_assistant_message": secret("done") })),
    ]
}

#[test]
fn nothing_that_is_said_or_read_in_a_session_reaches_a_file() {
    let root = tempfile::Builder::new()
        .prefix("gamebar-secrets-test-")
        .tempdir()
        .unwrap();
    let at = |dir: &str| root.path().join(dir);
    fs::create_dir(at("home")).unwrap();
    put_test_skin(&at("user"));
    let mut command = Command::new(env!("CARGO_BIN_EXE_claude-game-bar"));
    command.arg("bar").current_dir(root.path());
    for (key, _) in std::env::vars_os() {
        let key = key.to_string_lossy();
        if ["GAMEBAR_", "CLAUDE_"].iter().any(|p| key.starts_with(p)) {
            command.env_remove(key.as_ref());
        }
    }
    let mut bar = command
        .env("GAMEBAR_RUNTIME_DIR", at("rt"))
        .env("GAMEBAR_USER_DIR", at("user"))
        .env("CLAUDE_CONFIG_DIR", at("home"))
        .env("HOME", at("home"))
        .env("USERPROFILE", at("home"))
        .env("GAMEBAR_SKIN", "test")
        .env("GAMEBAR_INERT", "1")
        .env("ANTHROPIC_API_KEY", MARK)
        .env("GH_TOKEN", MARK)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = bar.stdin.take().unwrap();
    let stdout = BufReader::new(bar.stdout.take().unwrap());
    let (tell, frames) = mpsc::channel();
    std::thread::spawn(move || {
        for line in stdout.lines().map_while(Result::ok) {
            let line: Value = serde_json::from_str(&line).unwrap();
            if line["type"] == "frame" && tell.send(line["text"].to_string()).is_err() {
                return;
            }
        }
    });
    for line in session() {
        writeln!(stdin, "{line}").unwrap();
    }
    let mut seen = BTreeSet::new();
    let mut is_drawn = false;
    let end = Instant::now() + Duration::from_secs(4);
    while Instant::now() < end {
        look(root.path(), &mut seen);
        // The mark got as far as the screen, so it was in the bar's hands.
        is_drawn |= frames.try_iter().any(|text| text.contains("hush"));
        std::thread::sleep(Duration::from_millis(50));
    }
    drop(stdin);
    assert!(bar.wait().unwrap().success());
    look(root.path(), &mut seen);
    assert!(is_drawn, "no frame showed the marked text");
    let is_written = |start: &str| seen.iter().any(|name| name.starts_with(start));
    assert!(is_written("claude-game-bar-ratelimits-"), "{seen:?}");
}
