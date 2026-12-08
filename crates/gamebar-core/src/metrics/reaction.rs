//! The game-neutral reaction: what a face or a hotbar shows about the session right now.

use crate::js::{Obj, Value};

/// `buildReaction({ st, values, godUntil, exhausted, now })`: `{ expr, exprAge, flash, hp, god,
/// dead }`.
pub fn build_reaction(
    _st: &Value,
    _values: &Obj,
    _god_until: &Value,
    _exhausted: bool,
    _now: f64,
) -> Value {
    todo!("ported from src/metrics/reaction.js")
}

/// `calmReaction(values)`: the reaction of a session with nothing going on.
pub fn calm_reaction(_values: &Obj) -> Value {
    todo!("ported from src/metrics/reaction.js")
}
