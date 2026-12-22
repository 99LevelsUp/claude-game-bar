//! Metric values: everything a session reports, from its payload, its journal and the machine,
//! turned into raw values keyed by the metric catalogue.

pub mod account;
pub mod activity;
pub mod catalogue;
pub mod format;
pub mod journal;
pub mod models;
pub mod ratelimits;
#[cfg(test)]
mod ratelimits_tests;
pub mod reaction;
pub mod session;
pub mod subagents;
pub mod system;
pub mod tasks;
#[cfg(test)]
pub(crate) mod testhost;
pub mod value;

use serde_json::Value;

use crate::host::{Host, env_get, observe};
use crate::json::text;

use value::{Item, MetricValue, Values, put};

/// The wall clock in milliseconds, for the reads that use it instead of the render's `now` (a
/// recorded render keeps each reading).
pub fn wall_clock<H: Host + ?Sized>(host: &mut H) -> Result<f64, String> {
    observe(host, "clock.wall", |h| h.live("clock.wall", &Value::Null))?
        .as_f64()
        .ok_or_else(|| "clock.wall: not a number".to_owned())
}

/// The session's metric values. `data` is the render's own copy of the payload: the rate-limit
/// share rewrites its `rate_limits`. An outside read that fails is an error.
pub fn collect_values<H: Host + ?Sized>(
    host: &mut H,
    data: &mut Value,
    now: f64,
) -> Result<Values, String> {
    let sid = text(&data["session_id"]).to_owned();
    // Account-wide limits: the freshest reading any session of the same Claude account has seen
    // (see `ratelimits::sync_rate_limits`; the account comes from `account`). A brand-new chat that
    // has not called the API yet gets them too. GAMEBAR_RATELIMITS_SHARE=0 turns it off.
    data["rate_limits"] = ratelimits::plausible_rate_limits(&data["rate_limits"], now);
    let mut shared_rates = None;
    if env_get(host, "RATELIMITS_SHARE").as_deref() != Some("0") {
        // On a failure the session keeps its own.
        if let Ok((merged, rates)) = ratelimits::sync_rate_limits(host, &data["rate_limits"], &sid)
        {
            data["rate_limits"] = merged;
            shared_rates = Some(rates);
        }
    }
    let data: &Value = data;
    let st = tasks::load_state(host, &sid)?;
    let dir = tasks::tasks_dir(host, &sid);
    let disk = tasks::read_disk_tasks(host, dir.as_deref())?;
    let st = tasks::merge_disk_tasks(st, &disk);

    let mut values = session::build_values(host, data, &st["git"], now);
    let transcript = text(&data["transcript_path"]);
    values.extend(activity::activity_values(&st, now, |id| {
        subagents::subagent_meta(host, transcript, id)
    })?);
    values.extend(system::sys_values(host, session::folder(data), now)?);

    let advisor = session::advisor_info(host, transcript)?;
    let god_until = session::god_flash(host, &sid, advisor.consulted.as_deref(), now);
    if let Some(model) = advisor.model {
        values.insert("model.advisor", MetricValue::text(model));
    }
    let headroom = ratelimits::rate_health_value(host, data, shared_rates)?;
    put(
        &mut values,
        "limits.headroom",
        MetricValue::Percent,
        headroom,
    );
    // The newest model of each tier, learned from the models this session runs.
    let seen: Vec<String> = ["model.name", "model.advisor"]
        .into_iter()
        .filter_map(|key| values.get(key)?.as_text().map(str::to_owned))
        .collect();
    let family = models::model_family(host, &seen);
    let family = family.into_iter().map(|m| Item {
        key: m.tier,
        fields: vec![("name", MetricValue::text(m.name))],
    });
    values.insert("model.family", MetricValue::Items(family.collect()));
    let reaction = reaction::reaction_values(&st, &values, god_until, now);
    values.extend(reaction);
    Ok(values)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::{parse, stringify};
    use serde_json::json;
    use testhost::MemHost;

    const POOL: &str = "/rt/shared.json";

    fn window(p: f64, r: f64) -> Value {
        json!({ "used_percentage": p, "resets_at": r })
    }

    #[test]
    fn a_payload_without_windows_shows_the_pooled_ones() {
        let mut h = MemHost::new();
        h.set_env("GAMEBAR_RATELIMITS", POOL);
        let soon = (h.clock_ms / 1000.0).floor() + 4.0 * 3600.0;
        let pool = json!({
            "five_hour": window(40.0, soon - 3600.0),
            "seven_day": window(16.0, soon),
        });
        let file = json!({ "v": 1.0, "pool": pool });
        h.put(POOL, &stringify(&file));
        let now = h.clock_ms / 1000.0;
        let mut data = json!({ "session_id": "new", "cwd": "/work/p" });
        let c = collect_values(&mut h, &mut data, now).unwrap();
        assert_eq!(c["limits.per7d"].as_num(), Some(16.0));
        assert_eq!(c["limits.per5h"].as_num(), Some(40.0));
        assert_eq!(
            data["rate_limits"]["seven_day"]["used_percentage"].as_f64(),
            Some(16.0),
            "the payload's rate limits are the pooled ones"
        );
        let after = parse(&h.text(POOL).unwrap()).unwrap();
        assert_eq!(
            after["pool"]["seven_day"]["used_percentage"].as_f64(),
            Some(16.0),
            "the pool keeps its values"
        );

        // With sharing off a session keeps its own numbers, and one without any has none.
        h.set_env("GAMEBAR_RATELIMITS_SHARE", "0");
        let own =
            json!({ "five_hour": window(30.0, soon - 3600.0), "seven_day": window(12.0, soon) });
        let mut data = json!({ "session_id": "idle", "rate_limits": own });
        let c = collect_values(&mut h, &mut data, now).unwrap();
        assert_eq!(c["limits.per7d"].as_num(), Some(12.0));
        let mut data = json!({ "session_id": "new" });
        let c = collect_values(&mut h, &mut data, now).unwrap();
        assert!(!c.contains_key("limits.per7d"));
        // A reset time that cannot be real is not shown; its percentage is.
        let far = json!({ "five_hour": window(30.0, 9e9) });
        let mut data = json!({ "session_id": "far", "rate_limits": far });
        let c = collect_values(&mut h, &mut data, now).unwrap();
        assert_eq!(c["limits.per5h"].as_num(), Some(30.0));
        assert!(!c.contains_key("limits.reset5h"));
    }
}
