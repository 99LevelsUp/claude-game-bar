//! The game-neutral reaction a render hands to the layouts: what just happened in the session and
//! how hurt the player is. Games turn it into their own look (a face, heart colours).
//!
//!   expr     the last folded expression (`journal::EXPRESSIONS`) or null
//!   exprAge  seconds since that expression
//!   flash    the one reaction showing right now, with this precedence:
//!              "dead"   out of usage
//!              "god"    the advisor's god flash is active
//!              expr     one of the expressions above, for DECAY seconds
//!              "other"  any other expression string, for DECAY seconds
//!              null     nothing to show
//!   hp       the health row, 0 (healthy) .. 4 (nearly dead)
//!   god, dead  the god flash and exhaustion on their own

use crate::js::{Obj, Value};

use super::journal::EXPRESSIONS;
use super::ops::{js_min, nullish_or};

/// Seconds a reaction holds before relaxing to idle.
pub const DECAY: f64 = 1.5;

const HP_THRESHOLDS: [f64; 4] = [20.0, 40.0, 60.0, 80.0];

/// How many health thresholds the remaining headroom has dropped below.
pub fn hp_row(values: &Obj) -> f64 {
    let headroom = if values.has("health.headroom") {
        // The rate-limit health (see `ratelimits`): the distance to the first wall in 5h-budget
        // units, already in 0..100.
        values.at("health.headroom").to_number()
    } else if values.has("ratelimit.5h") || values.has("ratelimit.7d") {
        // Defensive fallback, should the health be absent: the tightest remaining budget.
        let rem5 = 100.0 - nullish_or(values.at("ratelimit.5h"), Value::Num(0.0)).to_number();
        let rem7 = if values.has("ratelimit.7d") {
            100.0 - values.at("ratelimit.7d").to_number()
        } else {
            100.0
        };
        js_min(rem5, rem7)
    } else {
        100.0 - nullish_or(values.at("context.hp"), Value::Num(0.0)).to_number()
    };
    HP_THRESHOLDS.iter().filter(|t| headroom < **t).count() as f64
}

/// `buildReaction({ st, values, godUntil, exhausted, now })`: `{ expr, exprAge, flash, hp, god,
/// dead }`.
pub fn build_reaction(
    st: &Value,
    values: &Obj,
    god_until: &Value,
    exhausted: bool,
    now: f64,
) -> Value {
    let expr = super::ops::or(st.get("expr"), Value::Null);
    let expr_age = now - super::ops::or(st.get("ts"), Value::Num(0.0)).to_number();
    let dead = exhausted;
    let god = now < god_until.to_number();
    let flash = if dead {
        Value::str("dead")
    } else if god {
        Value::str("god")
    } else if expr.truthy() && expr_age < DECAY {
        match expr.as_str() {
            Some(e) if EXPRESSIONS.contains(&e) => Value::str(e),
            _ => Value::str("other"),
        }
    } else {
        Value::Null
    };
    let mut o = Obj::new();
    o.set("expr", expr);
    o.set("exprAge", Value::Num(expr_age));
    o.set("flash", flash);
    o.set("hp", Value::Num(hp_row(values)));
    o.set("god", Value::Bool(god));
    o.set("dead", Value::Bool(dead));
    Value::Obj(o)
}

/// `calmReaction(values)`: the reaction when nothing happened: no expression, no flash, the health
/// row of `values`.
pub fn calm_reaction(values: &Obj) -> Value {
    let mut o = Obj::new();
    o.set("expr", Value::Null);
    o.set("exprAge", Value::Num(f64::INFINITY));
    o.set("flash", Value::Null);
    o.set("hp", Value::Num(hp_row(values)));
    o.set("god", Value::Bool(false));
    o.set("dead", Value::Bool(false));
    Value::Obj(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: f64 = 1793500000.0;

    fn values(pairs: &[(&str, f64)]) -> Obj {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), Value::Num(*v)))
            .collect()
    }

    /// The reaction of a state whose expression `expr` is `age` seconds old.
    fn react(expr: Option<&str>, age: f64, god_until: f64, exhausted: bool) -> Value {
        let st = match expr {
            Some(e) => crate::obj! { "expr" => e, "ts" => NOW - age },
            None => crate::obj! {},
        };
        build_reaction(
            &st,
            &values(&[("context.hp", 30.0)]),
            &Value::Num(god_until),
            exhausted,
            NOW,
        )
    }

    #[test]
    fn the_health_row_counts_thresholds_below_the_headroom() {
        assert_eq!(hp_row(&values(&[("context.hp", 5.0)])), 0.0);
        assert_eq!(hp_row(&values(&[("context.hp", 30.0)])), 1.0);
        assert_eq!(hp_row(&values(&[("context.hp", 95.0)])), 4.0);
        assert_eq!(
            hp_row(&values(&[("health.headroom", 50.0), ("context.hp", 5.0)])),
            2.0
        );
        assert_eq!(
            hp_row(&values(&[("ratelimit.5h", 70.0), ("ratelimit.7d", 10.0)])),
            3.0
        );
        assert_eq!(hp_row(&Obj::new()), 0.0);
    }

    #[test]
    fn each_expression_flashes_within_the_decay_window() {
        assert_eq!(EXPRESSIONS.len(), 5);
        for e in EXPRESSIONS {
            let r = react(Some(e), 0.5, 0.0, false);
            assert_eq!(
                crate::js::json_stringify(&r, "").unwrap(),
                format!(
                    r#"{{"expr":"{e}","exprAge":0.5,"flash":"{e}","hp":1,"god":false,"dead":false}}"#
                )
            );
        }
        let r = react(Some("ouch"), DECAY, 0.0, false);
        assert_eq!(DECAY, 1.5);
        assert!(matches!(r.get("flash"), Value::Null));
        assert_eq!(r.get("expr").as_str(), Some("ouch"));
        assert_eq!(r.get("exprAge").as_num(), Some(DECAY));
    }

    #[test]
    fn unknown_expressions_flash_as_other() {
        assert_eq!(
            react(Some("frown"), 0.5, 0.0, false).get("flash").as_str(),
            Some("other")
        );
        assert!(matches!(
            react(Some("frown"), 3.0, 0.0, false).get("flash"),
            Value::Null
        ));
        let none = react(None, 0.0, 0.0, false);
        assert!(matches!(none.get("expr"), Value::Null));
        assert!(matches!(none.get("flash"), Value::Null));
    }

    #[test]
    fn dead_wins_over_god_and_god_over_a_fresh_expression() {
        let dead = react(None, 0.0, 0.0, true);
        assert_eq!(dead.get("flash").as_str(), Some("dead"));
        assert!(dead.get("dead").truthy() && !dead.get("god").truthy());
        let god = react(None, 0.0, NOW + 1.0, false);
        assert_eq!(god.get("flash").as_str(), Some("god"));
        assert!(god.get("god").truthy() && !god.get("dead").truthy());
        assert!(matches!(
            react(None, 0.0, NOW, false).get("flash"),
            Value::Null
        ));
        let both = react(Some("ouch"), 0.1, NOW + 1.0, true);
        assert_eq!(both.get("flash").as_str(), Some("dead"));
        assert!(both.get("god").truthy() && both.get("dead").truthy());
        assert_eq!(
            react(Some("ouch"), 0.1, NOW + 1.0, false)
                .get("flash")
                .as_str(),
            Some("god")
        );
    }

    #[test]
    fn the_calm_reaction_takes_its_health_from_the_values() {
        let still = calm_reaction(&values(&[("context.hp", 95.0)]));
        assert!(matches!(still.get("flash"), Value::Null));
        assert_eq!(still.get("hp").as_num(), Some(4.0));
        assert_eq!(still.get("exprAge").as_num(), Some(f64::INFINITY));
    }
}
