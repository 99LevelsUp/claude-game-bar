//! The bar's directories and the names of the files its processes share.

use crate::host::{FsError, Host, env_get};
use crate::js::{Value, json_parse};

/// Every file the bar names starts with this prefix, except the savings accumulator.
pub const FILE_PREFIX: &str = "gamebar_";
/// The disk cache of a game that draws faces from images.
pub const FACES_PREFIX: &str = "gamebar_faces_";

/// A file-system-safe session key, shared by every process so they agree on file names: the id
/// (or "default") with every UTF-16 code unit outside `[A-Za-z0-9_-]` replaced by `_`, cut to 48
/// code units.
pub fn sid_key(id: &Value) -> String {
    let s = if id.truthy() {
        id.to_js_string()
    } else {
        "default".to_string()
    };
    let mut out = String::new();
    for unit in s.encode_utf16().take(48) {
        let c = char::from_u32(unit as u32)
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-');
        out.push(c.unwrap_or('_'));
    }
    out
}

/// The runtime directory: `GAMEBAR_RUNTIME_DIR` when set, else the platform's default, which
/// the host resolves (the temp directory on Windows, a private per-user directory on Linux).
pub fn runtime_dir<H: Host + ?Sized>(host: &mut H) -> String {
    match env_get(host, "RUNTIME_DIR") {
        Some(d) if !d.is_empty() => d,
        _ => host.default_runtime_dir(),
    }
}

/// The user directory: `GAMEBAR_USER_DIR`, else `~/.claude/claude-game-bar`.
pub fn user_dir<H: Host + ?Sized>(host: &mut H) -> String {
    match env_get(host, "USER_DIR") {
        Some(d) if !d.is_empty() => d,
        _ => {
            let home = host.home_dir();
            host.paths().join(&[&home, ".claude", "claude-game-bar"])
        }
    }
}

/// A session's checkpoint (the folded state) and journal (the events hooks append): next to
/// each other, so every process derives the same pair from the session id. `GAMEBAR_STATE`
/// overrides the checkpoint's path; the journal hangs off it.
pub struct StatePaths {
    pub checkpoint: String,
    pub journal: String,
}

pub fn state_paths<H: Host + ?Sized>(host: &mut H, session_id: &Value) -> StatePaths {
    let base = match env_get(host, "STATE") {
        Some(s) if !s.is_empty() => s,
        _ => {
            let rt = runtime_dir(host);
            let name = format!("{FILE_PREFIX}{}.json", sid_key(session_id));
            host.paths().join(&[&rt, &name])
        }
    };
    StatePaths {
        journal: format!("{base}.jsonl"),
        checkpoint: base,
    }
}

/// Every per-session file the render and the hooks name. Most sit next to the checkpoint, so
/// `GAMEBAR_STATE` relocates them.
pub struct SessionPaths {
    pub checkpoint: String,
    pub journal: String,
    /// The git probe's throttle marker.
    pub git: String,
    /// The bash-count probe's throttle marker.
    pub msys: String,
    /// The advisor consult cache.
    pub adv: String,
    /// The lean-ctx savings accumulator.
    pub savings: String,
}

pub fn session_paths<H: Host + ?Sized>(host: &mut H, session_id: &Value) -> SessionPaths {
    let StatePaths {
        checkpoint,
        journal,
    } = state_paths(host, session_id);
    let dir = host.paths().dirname(&checkpoint);
    let key = sid_key(session_id);
    let p = host.paths().clone();
    SessionPaths {
        git: p.join(&[&dir, &format!("{FILE_PREFIX}git_{key}.json")]),
        msys: p.join(&[&dir, &format!("{FILE_PREFIX}msys_{key}.json")]),
        adv: p.join(&[&dir, &format!("{FILE_PREFIX}adv_{key}.json")]),
        savings: p.join(&[&dir, &format!("savings_{key}.json")]),
        checkpoint,
        journal,
    }
}

/// A file's text, or None when it cannot be read. (Names from before 1.0.0 are not read.)
pub fn read_learned<H: Host + ?Sized>(host: &mut H, file: &str) -> Option<String> {
    host.read_text(file).ok()
}

/// A file's JSON, or None when it cannot be read or parsed.
pub fn read_json<H: Host + ?Sized>(host: &mut H, path: &str) -> Option<Value> {
    host.read_text(path).ok().and_then(|t| json_parse(&t).ok())
}

/// `writeAtomic`: the whole file at once.
pub fn write_atomic<H: Host + ?Sized>(host: &mut H, file: &str, text: &str) -> Result<(), FsError> {
    host.write(file, text.as_bytes())
}

/// A numeric setting: unset, empty or not a number means the default.
pub fn env_num(v: Option<&str>, dflt: f64) -> f64 {
    match v {
        Some(s) if !s.is_empty() => {
            let n = crate::js::string_to_number(s);
            if n.is_finite() { n } else { dflt }
        }
        _ => dflt,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_keys_are_file_safe() {
        assert_eq!(sid_key(&Value::str("abc-1_2")), "abc-1_2");
        assert_eq!(sid_key(&Value::str("a b/c")), "a_b_c");
        assert_eq!(sid_key(&Value::str("😀")), "__");
        assert_eq!(sid_key(&Value::Null), "default");
        assert_eq!(sid_key(&Value::str("x".repeat(60))).len(), 48);
    }

    #[test]
    fn numeric_settings_fall_back() {
        assert_eq!(env_num(None, 4.0), 4.0);
        assert_eq!(env_num(Some(""), 4.0), 4.0);
        assert_eq!(env_num(Some("x"), 4.0), 4.0);
        assert_eq!(env_num(Some("2"), 4.0), 2.0);
    }
}
