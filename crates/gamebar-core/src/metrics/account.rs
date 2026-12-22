//! The Claude account a render's rate limits belong to, as a short key.
//!
//! Rate limits are per Claude account, and a user may switch accounts on one machine. The session
//! payload does not name the account, but Claude Code keeps the logged-in one in its config file:
//! `.claude.json` in `CLAUDE_CONFIG_DIR`, else in the home directory, under
//! `oauthAccount.accountUuid`. The bar keeps only a short hash of that id (never the id or anything
//! else from the file), and names its account-wide files by it, so two accounts never share a
//! rate-limit pool.
//!
//! None when the file or the account cannot be read (an API-key login, an unreadable file): the bar
//! then uses its one shared pool, as before accounts were told apart. A session left open across an
//! account switch pools under the new account until it restarts.
//!
//! The file is read on every render; keeping the key in memory until the file's size or
//! modification time changes would give the same result within one render.

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::dirs::read_json;
use crate::host::{Host, observe};

const KEY_LEN: usize = 12;

/// The start of the text's SHA-256: names an account or a session without saying which it is.
pub fn short_hash(text: &str) -> String {
    let mut out = format!("{:x}", Sha256::digest(text.as_bytes()));
    out.truncate(KEY_LEN);
    out
}

/// Claude Code's config file.
pub fn claude_config_file<H: Host + ?Sized>(host: &H) -> String {
    match host.env("CLAUDE_CONFIG_DIR") {
        Some(dir) if !dir.is_empty() => host.paths().join(&[&dir, ".claude.json"]),
        _ => host.paths().join(&[&host.home_dir(), ".claude.json"]),
    }
}

/// The key of an account id; None for an empty one.
pub fn key_of_account(id: &str) -> Option<String> {
    let id = id.trim();
    (!id.is_empty()).then(|| short_hash(id))
}

/// The logged-in account's key, or None. The file is Claude Code's: a recorded render keeps only
/// the key.
pub fn account_key<H: Host + ?Sized>(host: &mut H) -> Result<Option<String>, String> {
    let key = observe(host, "account", |h| Ok(Value::from(read_account_key(h))))?;
    Ok(key.as_str().filter(|k| !k.is_empty()).map(str::to_owned))
}

fn read_account_key<H: Host + ?Sized>(host: &mut H) -> Option<String> {
    let file = claude_config_file(host);
    let config = read_json(host, &file)?;
    key_of_account(config["oauthAccount"]["accountUuid"].as_str()?)
}
