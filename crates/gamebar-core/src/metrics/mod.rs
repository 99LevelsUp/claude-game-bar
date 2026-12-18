//! Metric values: everything a session reports, from its payload, its journal and the machine,
//! turned into raw values keyed by the metric catalogue, and the game-neutral reaction.

pub mod account;
pub mod activity;
pub mod catalogue;
pub mod format;
pub mod journal;
pub mod models;
pub mod ops;
pub mod ratelimits;
#[cfg(test)]
mod ratelimits_tests;
pub mod reaction;
pub mod savings;
pub mod session;
pub mod subagents;
pub mod system;
pub mod tasks;
#[cfg(test)]
pub(crate) mod testhost;

use crate::host::{Host, env_get, observe};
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

/// `wallClock()`: the wall clock in milliseconds, for the reads that use it instead of the
/// render's `now` (a recorded render keeps each reading).
pub fn wall_clock<H: Host + ?Sized>(host: &mut H) -> Result<f64, String> {
    observe(host, "clock.wall", |h| {
        h.live("clock.wall", &Value::Undefined)
    })
    .map(|v| v.to_number())
}

/// A value's text: a link's text, a string as it is, anything else null.
fn text_of(v: &Value) -> Value {
    match v {
        Value::Obj(_) | Value::Arr(_) => v.get("text").clone(),
        Value::Str(_) => v.clone(),
        _ => Value::Null,
    }
}

/// `collectValues(data, env, now)`: the session's metric values. `data` is the render's own copy
/// of the payload: the rate-limit share rewrites its `rate_limits`. Returns the values, the folded
/// session state and the time the advisor's god face ends.
///
/// Where 3.x would throw (an outside read that failed, which only a replay that diverged from its
/// case can make happen), this gives no values and a fresh state; `try_collect_values` gives the
/// error instead.
pub fn collect_values<H: Host + ?Sized>(host: &mut H, data: &mut Value, now: f64) -> Collected {
    try_collect_values(host, data, now).unwrap_or_else(|_| Collected {
        values: Obj::new(),
        st: crate::obj! { "offset" => 0.0 },
        god_until: Value::Num(0.0),
    })
}

/// `collectValues`, with the error where 3.x would throw.
pub fn try_collect_values<H: Host + ?Sized>(
    host: &mut H,
    data: &mut Value,
    now: f64,
) -> Result<Collected, String> {
    // Account-wide limits: the freshest reading any session of the same Claude account has seen
    // (see `ratelimits::sync_rate_limits`; the account comes from `account`). A brand-new chat that
    // has not called the API yet gets them too. GAMEBAR_RATELIMITS_SHARE=0 turns it off. The shared
    // file read here is written back once, with the rate health, further down.
    let mut shared_rates = None;
    if env_get(host, "RATELIMITS_SHARE").as_deref() != Some("0") {
        let mine = data.get("rate_limits").clone();
        let sid = data.get("session_id").clone();
        // On a failure the session keeps its own.
        if let Ok((merged, rates)) = ratelimits::sync_rate_limits(host, &mine, &sid)
            && let Some(o) = data.as_obj_mut()
        {
            o.set("rate_limits", merged);
            shared_rates = Some(rates);
        }
        let empty = match data.get("rate_limits") {
            Value::Obj(o) => o.is_empty(),
            Value::Arr(a) => a.is_empty(),
            Value::Str(s) => s.is_empty(),
            _ => true,
        };
        if empty && let Some(o) = data.as_obj_mut() {
            o.remove("rate_limits");
        }
    }
    let data: &Value = data;
    let st = tasks::load_state(host, data)?;
    let dir = tasks::tasks_dir(host, data.get("session_id"));
    let disk = tasks::read_disk_tasks(host, &dir)?;
    let st = tasks::merge_disk_tasks(st, &disk);
    let workspace = ops::or_empty(data.get("workspace"));
    let cwd = ops::or(data.get("cwd"), workspace.get("current_dir").clone());

    let mut values = session::build_values(host, data, st.get("git"), now);
    let transcript = data.get("transcript_path").clone();
    let activity = activity::activity_values(&st, now, |id| {
        subagents::subagent_meta(host, &transcript, id)
    })?;
    let system = system::sys_values(host, &cwd, now)?;
    let savings = savings::stats_values(host, data, &cwd)?;
    for part in [activity, system, savings] {
        for (k, v) in part.entries() {
            values.set(k.clone(), v.clone());
        }
    }

    let adv = session::advisor_info(host, &ops::or(&transcript, Value::str("")))?;
    let (adv_model, adv_ts) = (adv.idx(0).clone(), adv.idx(1).clone());
    if adv_model.truthy() {
        values.set("advisor.model", adv_model);
    }
    let god_until = session::god_flash(host, data, &adv_ts, now);
    // The rate-based mugshot health: when present, the health row prefers it over the snapshot
    // headroom.
    if let Some(headroom) = ratelimits::rate_health_value(host, data, shared_rates)? {
        values.set("health.headroom", Value::Num(headroom));
    }
    // The model family the chat casts from, learned from the models this session runs.
    let seen = [
        text_of(values.at("model.name")),
        text_of(values.at("advisor.model")),
    ];
    let family = models::model_family(host, &seen);
    values.set(
        "model.family",
        Value::Arr(family.into_iter().map(Value::Str).collect()),
    );
    Ok(Collected {
        values,
        st,
        god_until,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::js::json_stringify;
    use crate::obj;
    use testhost::MemHost;

    const POOL: &str = "/rt/shared.json";

    fn window(p: f64, r: f64) -> Value {
        obj! { "used_percentage" => p, "resets_at" => r }
    }

    #[test]
    fn a_payload_without_windows_shows_the_pooled_ones() {
        let mut h = MemHost::new();
        h.set_env("GAMEBAR_RATELIMITS", POOL);
        let soon = (h.clock_ms / 1000.0).floor() + 4.0 * 3600.0;
        let pool = obj! {
            "five_hour" => window(40.0, soon - 3600.0),
            "seven_day" => window(16.0, soon),
        };
        h.put(POOL, &json_stringify(&pool, "").unwrap());
        let now = h.clock_ms / 1000.0;
        let mut data = obj! { "session_id" => "new", "cwd" => "/work/p" };
        let c = try_collect_values(&mut h, &mut data, now).unwrap();
        assert_eq!(c.values.at("ratelimit.7d").as_num(), Some(16.0));
        assert_eq!(c.values.at("ratelimit.5h").as_num(), Some(40.0));
        assert_eq!(
            data.get("rate_limits")
                .get("seven_day")
                .get("used_percentage")
                .as_num(),
            Some(16.0),
            "the payload's rate limits are the pooled ones"
        );
        let after = crate::js::json_parse(&h.text(POOL).unwrap()).unwrap();
        assert_eq!(
            after
                .get("pool")
                .get("seven_day")
                .get("used_percentage")
                .as_num(),
            Some(16.0),
            "the pool keeps its values"
        );

        // With sharing off a session keeps its own numbers, and one without any has none.
        h.set_env("GAMEBAR_RATELIMITS_SHARE", "0");
        let own =
            obj! { "five_hour" => window(30.0, soon - 3600.0), "seven_day" => window(12.0, soon) };
        let mut data = obj! { "session_id" => "idle", "rate_limits" => own };
        let c = try_collect_values(&mut h, &mut data, now).unwrap();
        assert_eq!(c.values.at("ratelimit.7d").as_num(), Some(12.0));
        let mut data = obj! { "session_id" => "new" };
        let c = try_collect_values(&mut h, &mut data, now).unwrap();
        assert!(!c.values.has("ratelimit.7d"));
    }
}
