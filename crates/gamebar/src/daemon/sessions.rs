//! The render state the daemon keeps per session, in memory only.
//!
//! A session is keyed as 3.x keys its files, by the file-safe key of the payload's `session_id`
//! (`sid_key`). It keeps its skin scripts' state between renders, as 3.x's daemon does, and the
//! bash count last written to its journal with where that line ends. A session not rendered within
//! the unrendered time to live (`GAMEBAR_UNRENDERED_TTL`, default one hour, 3.x's default for a session that
//! stopped drawing) is evicted and its state freed, unless a stream held open draws it: such a
//! session is never evicted, and its time to live starts when its last stream closes. The warning
//! store is not per session: 3.x's
//! daemon keeps one for the process, and so does this one.

use crate::env::env_millis;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use gamebar_core::render::ScriptState;

/// 3.x's default for `GAMEBAR_UNRENDERED_TTL`.
pub const DEFAULT_UNRENDERED_TTL: Duration = Duration::from_secs(60 * 60);

/// One session's kept state.
#[derive(Debug)]
pub struct Session {
    /// Its skin scripts' state.
    pub scripts: ScriptState,
    /// When it was last rendered.
    pub rendered_at: Instant,
    /// The bash count last written to its journal.
    pub count: Option<usize>,
    /// The journal's length right after that write, where the line ends.
    pub journal_len: u64,
    /// The line written. When it no longer stands where it ended, the journal was started again
    /// (a resumed or compacted session starts it again), so the count goes in again.
    pub journal_line: String,
}

/// Every session's kept state, by session key.
#[derive(Debug)]
pub struct Sessions {
    map: HashMap<String, Session>,
    ttl: Duration,
    /// How many open streams draw each session. A session held by one is never evicted; this is
    /// kept apart from the sessions, so a render that drops a session's state keeps its hold.
    held: HashMap<String, usize>,
}

impl Sessions {
    /// No sessions yet; a session not rendered for `ttl` is evicted.
    pub fn new(ttl: Duration) -> Sessions {
        Sessions {
            map: HashMap::new(),
            ttl,
            held: HashMap::new(),
        }
    }

    /// A stream opened on the session `key`: it is not evicted until every stream on it closes.
    pub fn hold(&mut self, key: &str) {
        *self.held.entry(key.to_owned()).or_default() += 1;
    }

    /// A stream on the session `key` closed at `now`. When it was the last, the session's time to
    /// live starts now.
    pub fn release(&mut self, key: &str, now: Instant) {
        let Some(n) = self.held.get_mut(key) else {
            return;
        };
        *n -= 1;
        if *n == 0 {
            self.held.remove(key);
            if let Some(s) = self.map.get_mut(key) {
                s.rendered_at = now;
            }
        }
    }

    /// The session `key`, made fresh when it is new, marked rendered at `now`.
    pub fn render(&mut self, key: &str, now: Instant) -> &mut Session {
        let s = self.map.entry(key.to_owned()).or_insert_with(|| Session {
            scripts: ScriptState::default(),
            rendered_at: now,
            count: None,
            journal_len: 0,
            journal_line: String::new(),
        });
        s.rendered_at = now;
        s
    }

    /// Drops the session `key` and its state.
    pub fn remove(&mut self, key: &str) {
        self.map.remove(key);
    }

    /// Drops every session that no stream holds and that was not rendered within the time to live
    /// before `now`; returns how many went.
    pub fn evict(&mut self, now: Instant) -> usize {
        let before = self.map.len();
        let (ttl, held) = (self.ttl, &self.held);
        self.map.retain(|key, s| {
            held.contains_key(key) || now.saturating_duration_since(s.rendered_at) < ttl
        });
        if self.map.is_empty() {
            self.map.shrink_to_fit();
        }
        before - self.map.len()
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn contains(&self, key: &str) -> bool {
        self.map.contains_key(key)
    }
}

/// The unrendered time to live from the setting's text, as 3.x's `envNum` reads it: unset, empty
/// or not a finite number means the default; a negative value evicts at once.
pub fn unrendered_ttl(setting: Option<&str>) -> Duration {
    env_millis(setting, DEFAULT_UNRENDERED_TTL)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_not_rendered_within_the_ttl_is_evicted() {
        let t0 = Instant::now();
        let mut s = Sessions::new(Duration::from_secs(10));
        s.render("a", t0)
            .scripts
            .set("n", gamebar_core::js::Value::Num(1.0));
        s.render("b", t0 + Duration::from_secs(5));
        assert_eq!(s.evict(t0 + Duration::from_secs(9)), 0);
        assert_eq!(s.evict(t0 + Duration::from_secs(10)), 1);
        assert!(!s.contains("a") && s.contains("b"));
        // Rendered again, it starts fresh.
        assert!(
            s.render("a", t0 + Duration::from_secs(11))
                .scripts
                .0
                .is_empty()
        );
        assert_eq!(s.evict(t0 + Duration::from_secs(30)), 2);
        assert!(s.is_empty());
    }

    #[test]
    fn a_render_keeps_the_session_alive() {
        let t0 = Instant::now();
        let mut s = Sessions::new(Duration::from_secs(10));
        s.render("a", t0);
        s.render("a", t0 + Duration::from_secs(8));
        assert_eq!(s.evict(t0 + Duration::from_secs(15)), 0);
        assert_eq!(s.len(), 1);
    }

    #[test]
    fn a_held_session_is_kept_and_its_ttl_starts_when_the_last_stream_closes() {
        let t0 = Instant::now();
        let s10 = Duration::from_secs(10);
        let mut s = Sessions::new(s10);
        s.hold("a");
        s.hold("a");
        s.render("a", t0);
        assert_eq!(s.evict(t0 + 5 * s10), 0);
        s.release("a", t0 + 5 * s10);
        assert_eq!(s.evict(t0 + 6 * s10), 0, "one stream still holds it");
        s.release("a", t0 + 6 * s10);
        assert_eq!(
            s.evict(t0 + 6 * s10 + s10 / 2),
            0,
            "its ttl starts at the close"
        );
        assert_eq!(s.evict(t0 + 7 * s10), 1);
        // A hold outlives the session's state, and a release of a key not held changes nothing.
        s.hold("b");
        s.render("b", t0);
        s.remove("b");
        s.render("b", t0);
        assert_eq!(s.evict(t0 + 9 * s10), 0);
        s.release("c", t0);
        assert!(s.contains("b"));
    }

    #[test]
    fn the_ttl_setting_reads_as_3x_reads_it() {
        assert_eq!(unrendered_ttl(None), Duration::from_secs(3600));
        assert_eq!(unrendered_ttl(Some("")), Duration::from_secs(3600));
        assert_eq!(unrendered_ttl(Some("soon")), Duration::from_secs(3600));
        assert_eq!(unrendered_ttl(Some("250")), Duration::from_millis(250));
        assert_eq!(unrendered_ttl(Some("-5")), Duration::ZERO);
        assert_eq!(unrendered_ttl(Some("1e300")), Duration::MAX);
    }
}
