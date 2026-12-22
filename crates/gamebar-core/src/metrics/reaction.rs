//! The skin-neutral reaction: what just happened in the session and how hurt the player is. A skin
//! turns it into its own look (a face, heart colours).

use serde_json::Value;

use crate::json::text;

use super::journal::EXPRESSIONS;
use super::value::{MetricValue, Values};

/// Seconds an expression flashes before relaxing to idle.
const DECAY: f64 = 1.5;

const HP_THRESHOLDS: [f64; 4] = [20.0, 40.0, 60.0, 80.0];

fn num(values: &Values, key: &str) -> Option<f64> {
    values.get(key).and_then(MetricValue::as_num)
}

/// How much of the usage limits is left in the window that has less, None without limits.
fn limits_left(values: &Values) -> Option<f64> {
    let used = ["limits.per5h", "limits.per7d"].map(|key| num(values, key));
    used.into_iter()
        .flatten()
        .map(|used| 100.0 - used)
        .reduce(f64::min)
}

/// How many health thresholds the remaining headroom is below: 0 (healthy) to 4 (nearly dead).
fn health(values: &Values) -> usize {
    // The estimated headroom is the distance to the first wall. Without it the tightest remaining
    // limit counts, then the context.
    let left = num(values, "limits.headroom")
        .or_else(|| limits_left(values))
        .unwrap_or_else(|| 100.0 - num(values, "context.used").unwrap_or(0.0));
    HP_THRESHOLDS.iter().filter(|t| left < **t).count()
}

/// Is the account out of usage? Without limits a full context counts.
fn exhausted(values: &Values) -> bool {
    match limits_left(values) {
        Some(left) => left <= 0.0,
        None => num(values, "context.used").is_some_and(|used| used >= 99.0),
    }
}

/// The reaction of the folded state `st` and the session's `values`; the advisor's god flash holds
/// until `god_until`.
///
/// - `reaction.expression`: the last event's expression, absent before the first one.
/// - `reaction.flash`: the one reaction to show right now, the first of `dead` (out of usage),
///   `god` (an advisor consult), the expression while it is fresh (`other` for one that is not
///   known); absent when there is none.
/// - `reaction.health`: the health level.
pub fn reaction_values(st: &Value, values: &Values, god_until: f64, now: f64) -> Values {
    let mut v = Values::new();
    let mut name = |key, name: &str| v.insert(key, MetricValue::Enum(name.to_owned()));
    let expression = Some(text(&st["expr"])).filter(|e| !e.is_empty());
    if let Some(e) = expression {
        name("reaction.expression", e);
    }
    let fresh = now - st["ts"].as_f64().unwrap_or(0.0) < DECAY;
    let flash = if exhausted(values) {
        Some("dead")
    } else if now < god_until {
        Some("god")
    } else {
        let known = |e| if EXPRESSIONS.contains(&e) { e } else { "other" };
        expression.filter(|_| fresh).map(known)
    };
    if let Some(flash) = flash {
        name("reaction.flash", flash);
    }
    v.insert("reaction.health", MetricValue::Count(health(values) as f64));
    v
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

    fn level(pairs: &[(&'static str, f64)]) -> usize {
        health(&values(pairs))
    }

    /// The expression and the flash of a state whose expression `expr` is `age` seconds old.
    fn react(
        expr: Option<&str>,
        age: f64,
        god_until: f64,
        used: &[(&'static str, f64)],
    ) -> (Option<String>, Option<String>) {
        let st = match expr {
            Some(e) => json!({ "expr": e, "ts": NOW - age }),
            None => json!({}),
        };
        let v = reaction_values(&st, &values(used), god_until, NOW);
        let name = |key: &str| v.get(key)?.as_text().map(str::to_owned);
        (name("reaction.expression"), name("reaction.flash"))
    }

    fn flash(expr: Option<&str>, age: f64, god_until: f64, used: f64) -> Option<String> {
        react(expr, age, god_until, &[("limits.per5h", used)]).1
    }

    #[test]
    fn the_health_level_counts_thresholds_above_what_is_left() {
        assert_eq!(level(&[("context.used", 5.0)]), 0);
        assert_eq!(level(&[("context.used", 30.0)]), 1);
        assert_eq!(level(&[("context.used", 95.0)]), 4);
        assert_eq!(
            level(&[("limits.headroom", 50.0), ("context.used", 5.0)]),
            2
        );
        assert_eq!(level(&[("limits.per5h", 70.0), ("limits.per7d", 10.0)]), 3);
        assert_eq!(level(&[]), 0);
        let v = reaction_values(&json!({}), &values(&[("context.used", 95.0)]), 0.0, NOW);
        assert_eq!(v["reaction.health"], MetricValue::Count(4.0));
    }

    #[test]
    fn each_expression_flashes_while_it_is_fresh() {
        assert_eq!(EXPRESSIONS.len(), 5);
        for e in EXPRESSIONS {
            let shown = Some(e.to_owned());
            assert_eq!(
                react(Some(e), 1.4, 0.0, &[]),
                (shown.clone(), shown.clone())
            );
            assert_eq!(react(Some(e), 1.5, 0.0, &[]), (shown, None));
        }
        assert_eq!(react(None, 0.0, 0.0, &[]), (None, None));
    }

    #[test]
    fn an_unknown_expression_flashes_as_other() {
        assert_eq!(
            flash(Some("frown"), 0.5, 0.0, 0.0).as_deref(),
            Some("other")
        );
        assert_eq!(flash(Some("frown"), 3.0, 0.0, 0.0), None);
    }

    #[test]
    fn dead_wins_over_god_and_god_over_a_fresh_expression() {
        assert_eq!(
            flash(Some("ouch"), 0.1, NOW + 1.0, 100.0).as_deref(),
            Some("dead")
        );
        assert_eq!(
            flash(Some("ouch"), 0.1, NOW + 1.0, 99.0).as_deref(),
            Some("god")
        );
        assert_eq!(flash(Some("ouch"), 0.1, NOW, 99.0).as_deref(), Some("ouch"));
        assert_eq!(flash(None, 0.0, NOW, 0.0), None);
    }

    #[test]
    fn a_full_context_kills_only_without_limits() {
        let dead = |used: &[(&'static str, f64)]| react(None, 0.0, 0.0, used).1.is_some();
        assert!(dead(&[("context.used", 99.0)]));
        assert!(!dead(&[("context.used", 98.0)]));
        assert!(!dead(&[("context.used", 100.0), ("limits.per5h", 10.0)]));
        assert!(dead(&[("limits.per5h", 10.0), ("limits.per7d", 100.0)]));
        assert!(!dead(&[]));
    }
}
