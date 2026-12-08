//! The Claude account a render's rate limits belong to, as a short key.
//!
//! Rate limits are per Claude account, and a user may switch accounts on one machine. The session
//! payload does not name the account, but Claude Code keeps the logged-in one in its config file:
//! `.claude.json` in `CLAUDE_CONFIG_DIR`, else in the home directory, under
//! `oauthAccount.accountUuid`. The bar keeps only a short hash of that id (never the id or anything
//! else from the file), and names its account-wide files by it, so two accounts never share a
//! rate-limit pool.
//!
//! Null when the file or the account cannot be read (an API-key login, an unreadable file): the bar
//! then uses its one shared pool, as before accounts were told apart. A session left open across an
//! account switch pools under the new account until it restarts.
//!
//! 3.x kept the key in memory and read the file again only when its size or modification time
//! changed; within one render the result is the same, so the port reads it each time.

use crate::host::{Host, observe};
use crate::js::{Value, js_trim, json_parse};

use super::ops::sha256_hex;

const KEY_LEN: usize = 12;

/// Claude Code's config file.
pub fn claude_config_file<H: Host + ?Sized>(host: &H) -> String {
    match host.env("CLAUDE_CONFIG_DIR") {
        Some(dir) if !dir.is_empty() => host.paths().join(&[&dir, ".claude.json"]),
        _ => host.paths().join(&[&host.home_dir(), ".claude.json"]),
    }
}

/// The key of an account id, or null.
pub fn key_of_account(id: &Value) -> Value {
    match id.as_str() {
        Some(s) if !js_trim(s).is_empty() => Value::Str(sha256_hex(js_trim(s), KEY_LEN)),
        _ => Value::Null,
    }
}

/// The logged-in account's key, or null. The file is Claude Code's: a recorded render keeps only
/// the key.
pub fn account_key<H: Host + ?Sized>(host: &mut H) -> Result<Value, String> {
    observe(host, "account", |h| Ok(read_account_key(h)))
}

fn read_account_key<H: Host + ?Sized>(host: &mut H) -> Value {
    let file = claude_config_file(host);
    if host.stat(&file).is_err() {
        return Value::Null;
    }
    match host.read_text(&file).ok().map(|t| json_parse(&t)) {
        Some(Ok(v)) => key_of_account(v.get("oauthAccount").get("accountUuid")),
        _ => Value::Null,
    }
}
