//! Metric values: everything a session reports, from its payload, its journal and the machine,
//! turned into raw values keyed by the metric catalogue, and the game-neutral reaction.

pub mod catalogue;
pub mod format;
pub mod models;
pub mod reaction;

use crate::host::Host;
use crate::js::{Obj, Value};

/// What a session's payload, journal and outside reads give.
pub struct Collected {
    /// The metric values by catalogue key.
    pub values: Obj,
    /// The folded session state (the checkpoint's contents).
    pub st: Value,
    /// Until when the "god mode" face holds, or undefined.
    pub god_until: Value,
}

/// `collectValues(data, env, now)`: the session's metric values. `data` is the payload; the
/// rate-limit merge rewrites its `rate_limits`.
pub fn collect_values<H: Host + ?Sized>(_host: &mut H, _data: &mut Value, _now: f64) -> Collected {
    todo!("ported from src/metrics/index.js")
}
