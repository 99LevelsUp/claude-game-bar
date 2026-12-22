//! System values: RAM, CPU (aggregate and per core), disk use and the clock.
//!
//! The machine's readings come from the host's live reads (`Host::live`), each named after the
//! recorded read it answers:
//! - `sys.ram`, no arguments: `{ "free": bytes, "total": bytes }` (Node's `os.freemem()` and
//!   `os.totalmem()`), or an error.
//! - `sys.cpu`, no arguments: one `{ "total": ms, "idle": ms }` per core, in `os.cpus()` order,
//!   `total` being the sum of all of the core's times (user, nice, sys, idle, irq) and `idle` its
//!   idle time; or an error.
//! - `sys.disk`, the payload's working directory (a string) or null for the process's own:
//!   `{ "blocks": n, "bfree": n }` of the file system holding it (Node's `statfsSync`), or an error.
//! - `sys.clock`, the render's `now` in seconds: the local time of day at `now` in whole seconds
//!   since midnight (`hours * 3600 + minutes * 60 + seconds`).
//! - `clock.wall`, no arguments: milliseconds since the epoch (`Date.now()`).

use serde_json::{Value, json};

use crate::ansi::pyround;
use crate::dirs::{cpu_sample_path, env_num, read_json};
use crate::host::{Host, env_get, observe};
use crate::json::{is_set, num, stringify};

use super::catalogue::Source;
use super::value::{MetricValue, Values, put};

/// Minimum interval between CPU snapshots; below it per-core deltas are tick-quantised noise.
/// `GAMEBAR_COLLECT_MS` (a positive number of ms) overrides it.
const CPU_MIN_MS: f64 = 1000.0;

fn collect_ms<H: Host + ?Sized>(host: &H) -> f64 {
    let set = env_num(env_get(host, "COLLECT_MS").as_deref(), CPU_MIN_MS);
    if set > 0.0 { set } else { CPU_MIN_MS }
}

fn ram_percent<H: Host + ?Sized>(host: &mut H) -> Option<f64> {
    let r = host.live("sys.ram", &Value::Null).ok()?;
    let (free, total) = (r["free"].as_f64()?, r["total"].as_f64()?);
    Some(pyround((1.0 - free / total) * 100.0))
}

/// Should the CPU values be computed again, or the kept result held? Again on a cold start, a
/// snapshot without `ts`, a missing kept result, or once `min_ms` has passed. Holding in between
/// keeps a burst of fast refreshes from sampling a sub-tick interval.
pub fn should_sample_cpu(prev: &Value, now: f64, min_ms: f64) -> bool {
    let recent = prev["ts"].as_f64().is_some_and(|ts| now - ts < min_ms);
    !(recent && is_set(&prev["result"]))
}

/// The busy fraction between two cumulative `{ total, idle }`; None when no time passed.
fn cpu_util(prev: &Value, cur: &Value) -> Option<f64> {
    let delta = |k: &str| Some(cur[k].as_f64()? - prev[k].as_f64()?);
    let (dt, di) = (delta("total")?, delta("idle")?);
    (dt > 0.0).then(|| (1.0 - di / dt).clamp(0.0, 1.0))
}

/// Two cumulative CPU snapshots as the aggregate percent (`system.cpu`, 0..100) and the per-core
/// use (`system.cores`, 0..1 each): `{ cpu, cores }`. A cold start (`prev` null) or a different core
/// count gives null for that field. A core with no elapsed time reads 0.
pub fn cpu_deltas(prev: &Value, cur: &Value) -> Value {
    let cpu = cpu_util(prev, cur).map(|c| num(pyround(c * 100.0)));
    let cores = match (prev["cores"].as_array(), cur["cores"].as_array()) {
        (Some(p), Some(c)) if p.len() == c.len() => {
            let used = p.iter().zip(c).map(|(p, c)| cpu_util(p, c).unwrap_or(0.0));
            Some(used.map(num).collect::<Vec<Value>>())
        }
        _ => None,
    };
    json!({ "cpu": cpu, "cores": cores })
}

/// Each core's cumulative `{ total, idle }` and the wall clock they were read at, or null.
fn cpu_sample<H: Host + ?Sized>(host: &mut H) -> Value {
    let Ok(Value::Array(cores)) = host.live("sys.cpu", &Value::Null) else {
        return Value::Null;
    };
    let now = host.live("clock.wall", &Value::Null).unwrap_or_default();
    json!({ "now": now, "cores": cores })
}

/// The CPU use since the last sample, None when the machine gives no reading.
fn cpu_metrics<H: Host + ?Sized>(host: &mut H) -> Option<Value> {
    let sample = observe(host, "sys.cpu", |h| Ok(cpu_sample(h))).ok()?;
    let (now, cores) = (sample["now"].as_f64()?, sample["cores"].as_array()?);
    let sum = |k: &str| num(cores.iter().filter_map(|c| c[k].as_f64()).sum());
    let mut cur = json!({
        "ts": num(now),
        "total": sum("total"),
        "idle": sum("idle"),
        "cores": cores,
    });
    let cache = cpu_sample_path(host);
    let prev = read_json(host, &cache).unwrap_or_default();
    // Windows updates the CPU times only on the ~15.6 ms scheduler tick, so a per-core delta over
    // a sub-second interval is mostly tick quantisation. The bar refreshes on every action, often
    // milliseconds apart, so the values are computed again only once the collect interval has
    // passed, holding the last result (and the old snapshot) in between.
    if !should_sample_cpu(&prev, now, collect_ms(host)) {
        return Some(prev["result"].clone());
    }
    let result = cpu_deltas(&prev, &cur);
    cur["result"] = result.clone();
    let _ = host.write(&cache, stringify(&cur).as_bytes());
    Some(result)
}

/// One reading of `source`, None when it failed. `cwd` is the session's working directory (the disk
/// reading's), "" for the process's own. The first CPU reading has nothing to compare with: it
/// succeeds and gives no value.
pub fn measure<H: Host + ?Sized>(
    host: &mut H,
    source: Source,
    cwd: &str,
    now: f64,
) -> Option<Values> {
    let mut v = Values::new();
    match source {
        Source::Memory => {
            let ram = observe(host, "sys.ram", |h| {
                Ok(ram_percent(h).map_or(Value::Null, num))
            });
            let used = ram.ok()?.as_f64()?;
            put(&mut v, "system.memory", MetricValue::Percent, used);
        }
        Source::Cpu => {
            let cpu = cpu_metrics(host)?;
            let total = cpu["cpu"].as_f64();
            put(&mut v, "system.cpu", MetricValue::Percent, total);
            if let Some(cores) = cpu["cores"].as_array() {
                let used = cores.iter().filter_map(Value::as_f64).collect();
                v.insert("system.cores", MetricValue::Series(used));
            }
        }
        Source::Disk => {
            let dir = Some(cwd).filter(|d| !d.is_empty());
            let disk = observe(host, "sys.disk", |h| h.live("sys.disk", &json!(dir))).ok()?;
            let (blocks, bfree) = (disk["blocks"].as_f64()?, disk["bfree"].as_f64()?);
            let used = pyround(((blocks - bfree) / blocks) * 100.0);
            put(&mut v, "system.disk", MetricValue::Percent, used);
        }
        Source::Clock => {
            let clock = observe(host, "sys.clock", |h| h.live("sys.clock", &num(now)));
            let time = clock.ok()?.as_f64()?;
            put(&mut v, "system.clock", MetricValue::Time, time);
        }
        _ => return None,
    }
    Some(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metrics::testhost::MemHost;
    use serde_json::Map;

    fn core(total: f64, idle: f64) -> Value {
        json!({ "total": total, "idle": idle })
    }

    fn snapshot(total: f64, idle: f64, cores: Option<Vec<Value>>) -> Value {
        let mut o = Map::new();
        o.insert("total".into(), json!(total));
        o.insert("idle".into(), json!(idle));
        if let Some(c) = cores {
            o.insert("cores".into(), Value::Array(c));
        }
        Value::Object(o)
    }

    fn cores_of(r: &Value) -> Vec<f64> {
        r["cores"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c.as_f64().unwrap())
            .collect()
    }

    #[test]
    fn per_core_use_from_two_snapshots() {
        let prev = snapshot(
            200.0,
            200.0,
            Some(vec![core(100.0, 100.0), core(100.0, 100.0)]),
        );
        let cur = snapshot(
            400.0,
            250.0,
            Some(vec![core(200.0, 150.0), core(200.0, 100.0)]),
        );
        let r = cpu_deltas(&prev, &cur);
        assert_eq!(cores_of(&r), [0.5, 1.0]);
        assert_eq!(r["cpu"].as_f64(), Some(75.0));

        // A cold start gives nothing.
        let r = cpu_deltas(
            &Value::Null,
            &snapshot(100.0, 50.0, Some(vec![core(100.0, 50.0)])),
        );
        assert!(r["cpu"].is_null() && r["cores"].is_null());

        // A core with no elapsed time reads 0.
        let same = snapshot(100.0, 50.0, Some(vec![core(100.0, 50.0)]));
        assert_eq!(cores_of(&cpu_deltas(&same, &same)), [0.0]);

        // An old snapshot without cores: no cores, the aggregate still.
        let r = cpu_deltas(
            &snapshot(200.0, 200.0, None),
            &snapshot(
                400.0,
                250.0,
                Some(vec![core(200.0, 125.0), core(200.0, 125.0)]),
            ),
        );
        assert!(r["cores"].is_null());
        assert_eq!(r["cpu"].as_f64(), Some(75.0));
    }

    #[test]
    fn the_sample_is_held_for_the_collect_interval() {
        let now = 10000.0;
        let kept = |ts: f64, result: Value| json!({ "ts": ts, "result": result });
        assert!(should_sample_cpu(&Value::Null, now, CPU_MIN_MS));
        assert!(!should_sample_cpu(
            &kept(now - 500.0, json!({ "cpu": 1.0 })),
            now,
            CPU_MIN_MS
        ));
        assert!(should_sample_cpu(
            &kept(now - 2000.0, json!({ "cpu": 1.0 })),
            now,
            CPU_MIN_MS
        ));
        assert!(should_sample_cpu(
            &kept(now - 500.0, Value::Null),
            now,
            CPU_MIN_MS
        ));
        let legacy = json!({ "total": 1.0, "idle": 1.0, "cores": Value::Array(vec![]) });
        assert!(should_sample_cpu(&legacy, now, CPU_MIN_MS));
    }

    #[test]
    fn the_machine_readings_become_values() {
        let mut h = MemHost::new();
        let live = |h: &mut MemHost, name: &str, v: Value| {
            h.live.entry(name.to_string()).or_default().push_back(v);
        };
        live(&mut h, "sys.ram", json!({ "free": 25.0, "total": 100.0 }));
        live(&mut h, "sys.cpu", Value::Array(vec![core(1000.0, 500.0)]));
        live(
            &mut h,
            "sys.disk",
            json!({ "blocks": 1000.0, "bfree": 390.0 }),
        );
        live(&mut h, "sys.clock", json!(9000.0));
        let sys_values = |h: &mut MemHost, cwd: &str, now: f64| -> Values {
            [Source::Memory, Source::Cpu, Source::Disk, Source::Clock]
                .into_iter()
                .filter_map(|source| measure(h, source, cwd, now))
                .flatten()
                .collect()
        };
        let v = sys_values(&mut h, "/work", 1.0);
        assert_eq!(v["system.memory"].as_num(), Some(75.0));
        assert!(
            !v.contains_key("system.cpu"),
            "the first sample has nothing to compare with"
        );
        assert_eq!(v["system.disk"].as_num(), Some(61.0));
        assert_eq!(v["system.clock"].as_num(), Some(9000.0));
        // A second sample a second later gives the use in between.
        h.clock_ms += 1000.0;
        live(&mut h, "sys.cpu", Value::Array(vec![core(2000.0, 750.0)]));
        let v = sys_values(&mut h, "", 2.0);
        assert!(
            !v.contains_key("system.memory") && !v.contains_key("system.disk"),
            "no reading, no value"
        );
        assert_eq!(v["system.cpu"].as_num(), Some(75.0));
        assert_eq!(v["system.cores"], MetricValue::Series(vec![0.75]));
    }
}
