//! The game-neutral reaction a render hands to the layouts: what just happened in the session and
//! how hurt the player is. Games turn it into their own look (a face, heart colours).
//!
//!   expr     the last folded expression (`journal::EXPRESSIONS`) or None
//!   expr_age seconds since that expression
//!   flash    the one reaction showing right now, with this precedence:
//!              "dead"   out of usage
//!              "god"    the advisor's god flash is active
//!              expr     one of the expressions above, for DECAY seconds
//!              "other"  any other expression string, for DECAY seconds
//!              None     nothing to show
//!   hp       the health row, 0 (healthy) .. 4 (nearly dead)
//!   god, dead  the god flash and exhaustion on their own

use serde_json::Value;

use crate::json::text;

use super::journal::EXPRESSIONS;
use super::value::{MetricValue, Values};

/// Seconds a reaction holds before relaxing to idle.
pub const DECAY: f64 = 1.5;

const HP_THRESHOLDS: [f64; 4] = [20.0, 40.0, 60.0, 80.0];

/// How many health thresholds the remaining headroom has dropped below.
pub fn hp_row(values: &Values) -> usize {
    let num = |key: &str| values.get(key).and_then(MetricValue::as_num);
    // The rate-limit health (see `ratelimits`) is the distance to the first wall in 5h-budget
    // units, already in 0..100. Without it the tightest remaining budget counts, then the context.
    let headroom = num("limits.headroom").unwrap_or_else(|| {
        let limits = [num("limits.per5h"), num("limits.per7d")];
        limits
            .into_iter()
            .flatten()
            .map(|used| 100.0 - used)
            .reduce(f64::min)
            .unwrap_or(100.0 - num("context.used").unwrap_or(0.0))
    });
    HP_THRESHOLDS.iter().filter(|t| headroom < **t).count()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reaction {
    pub expr: Option<String>,
    pub expr_age: f64,
    pub flash: Option<&'static str>,
    pub hp: usize,
    pub god: bool,
    pub dead: bool,
}

/// The reaction of the folded state `st`; the god flash holds until `god_until`.
pub fn build_reaction(
    st: &Value,
    values: &Values,
    god_until: f64,
    exhausted: bool,
    now: f64,
) -> Reaction {
    let expr = Some(text(&st["expr"])).filter(|e| !e.is_empty());
    let expr_age = now - st["ts"].as_f64().unwrap_or(0.0);
    let god = now < god_until;
    let flash = if exhausted {
        Some("dead")
    } else if god {
        Some("god")
    } else if expr_age < DECAY {
        expr.map(|e| *EXPRESSIONS.iter().find(|k| **k == e).unwrap_or(&"other"))
    } else {
        None
    };
    Reaction {
        expr: expr.map(str::to_owned),
        expr_age,
        flash,
        hp: hp_row(values),
        god,
        dead: exhausted,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: f64 = 1793500000.0;

    fn values(pairs: &[(&'static str, f64)]) -> Values {
        pairs
            .iter()
            .map(|(k, v)| (*k, MetricValue::Percent(*v)))
            .collect()
    }

    /// The reaction of a state whose expression `expr` is `age` seconds old.
    fn react(expr: Option<&str>, age: f64, god_until: f64, exhausted: bool) -> Reaction {
        let st = match expr {
            Some(e) => json!({ "expr": e, "ts": NOW - age }),
            None => json!({}),
        };
        let values = values(&[("context.used", 30.0)]);
        build_reaction(&st, &values, god_until, exhausted, NOW)
    }

    #[test]
    fn the_health_row_counts_thresholds_below_the_headroom() {
        assert_eq!(hp_row(&values(&[("context.used", 5.0)])), 0);
        assert_eq!(hp_row(&values(&[("context.used", 30.0)])), 1);
        assert_eq!(hp_row(&values(&[("context.used", 95.0)])), 4);
        assert_eq!(
            hp_row(&values(&[("limits.headroom", 50.0), ("context.used", 5.0)])),
            2
        );
        assert_eq!(
            hp_row(&values(&[("limits.per5h", 70.0), ("limits.per7d", 10.0)])),
            3
        );
        assert_eq!(hp_row(&Values::new()), 0);
    }

    #[test]
    fn each_expression_flashes_within_the_decay_window() {
        assert_eq!(EXPRESSIONS.len(), 5);
        for e in EXPRESSIONS {
            assert_eq!(
                react(Some(e), 0.5, 0.0, false),
                Reaction {
                    expr: Some(e.to_owned()),
                    expr_age: 0.5,
                    flash: Some(e),
                    hp: 1,
                    god: false,
                    dead: false,
                }
            );
        }
        let r = react(Some("ouch"), DECAY, 0.0, false);
        assert_eq!(DECAY, 1.5);
        assert_eq!((r.flash, r.expr_age), (None, DECAY));
        assert_eq!(r.expr.as_deref(), Some("ouch"));
    }

    #[test]
    fn unknown_expressions_flash_as_other() {
        assert_eq!(react(Some("frown"), 0.5, 0.0, false).flash, Some("other"));
        assert_eq!(react(Some("frown"), 3.0, 0.0, false).flash, None);
        let none = react(None, 0.0, 0.0, false);
        assert_eq!((none.expr, none.flash), (None, None));
    }

    #[test]
    fn dead_wins_over_god_and_god_over_a_fresh_expression() {
        let dead = react(None, 0.0, 0.0, true);
        assert_eq!(
            (dead.flash, dead.dead, dead.god),
            (Some("dead"), true, false)
        );
        let god = react(None, 0.0, NOW + 1.0, false);
        assert_eq!((god.flash, god.dead, god.god), (Some("god"), false, true));
        assert_eq!(react(None, 0.0, NOW, false).flash, None);
        let both = react(Some("ouch"), 0.1, NOW + 1.0, true);
        assert_eq!(
            (both.flash, both.dead, both.god),
            (Some("dead"), true, true)
        );
        assert_eq!(
            react(Some("ouch"), 0.1, NOW + 1.0, false).flash,
            Some("god")
        );
    }
}
