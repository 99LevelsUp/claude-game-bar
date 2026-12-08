//! System values: RAM, CPU (aggregate and per core), disk use and the clock.
//!
//! The machine's readings come from the host's live reads (`Host::live`), each named after the
//! recorded read it answers:
//! - `sys.ram`, no arguments: `{ "free": bytes, "total": bytes }` (Node's `os.freemem()` and
//!   `os.totalmem()`), or an error.
//! - `sys.cpu`, no arguments: one `{ "total": ms, "idle": ms }` per core, in `os.cpus()` order,
//!   `total` being the sum of all of the core's times (user, nice, sys, idle, irq) and `idle` its
//!   idle time; or an error.
//! - `sys.disk`, the payload's working directory (a string) or undefined for the process's own:
//!   `{ "blocks": n, "bfree": n }` of the file system holding it (Node's `statfsSync`), or an error.
//! - `sys.clock`, the render's `now` in seconds: the local time of day at `now` in whole seconds
//!   since midnight (`hours * 3600 + minutes * 60 + seconds`).
//! - `clock.wall`, no arguments: milliseconds since the epoch (`Date.now()`).

use crate::ansi::pyround;
use crate::dirs::{FILE_PREFIX, runtime_dir};
use crate::host::{Host, env_get, observe};
use crate::js::{Obj, Value, json_parse, json_stringify, string_to_number};

use super::ops::{js_max, js_min, spread};

/// Minimum interval between CPU snapshots; below it per-core deltas are tick-quantised noise.
/// `GAMEBAR_COLLECT_MS` (a positive number of ms) overrides it.
const CPU_MIN_MS: f64 = 1000.0;

fn collect_ms<H: Host + ?Sized>(host: &H) -> f64 {
    match env_get(host, "COLLECT_MS") {
        Some(v) if !v.is_empty() => {
            let n = string_to_number(&v);
            if n.is_finite() && n > 0.0 {
                n
            } else {
                CPU_MIN_MS
            }
        }
        _ => CPU_MIN_MS,
    }
}

fn ram_percent<H: Host + ?Sized>(host: &mut H) -> Value {
    match host.live("sys.ram", &Value::Undefined) {
        Ok(r) => {
            let (free, total) = (r.get("free").to_number(), r.get("total").to_number());
            Value::Num(pyround((1.0 - free / total) * 100.0))
        }
        Err(_) => Value::Null,
    }
}

/// Should the CPU values be computed again, or the kept result held? Again on a cold start, a
/// snapshot without `ts`, a missing kept result, or once `min_ms` has passed. Holding in between
/// keeps a burst of fast refreshes from sampling a sub-tick interval.
pub fn should_sample_cpu(prev: &Value, now: f64, min_ms: f64) -> bool {
    let hold = prev.truthy()
        && prev.get("ts").as_num().is_some_and(|ts| now - ts < min_ms)
        && prev.get("result").truthy();
    !hold
}

/// A core's busy fraction over a cumulative-time delta; None when no time passed.
fn cpu_util(dt: f64, di: f64) -> Option<f64> {
    (dt > 0.0).then(|| js_max(0.0, js_min(1.0, 1.0 - di / dt)))
}

/// Two cumulative CPU snapshots as the aggregate percent (`sys.cpu`, 0..100) and the per-core
/// use (`sys.cores`, 0..1 each): `{ cpu, cores }`. A cold start (no `prev`) or a different core
/// count gives null for that field. A core with no elapsed time reads 0.
pub fn cpu_deltas(prev: &Value, cur: &Value) -> Value {
    let mut out = Obj::new();
    if !prev.truthy() {
        out.set("cpu", Value::Null);
        out.set("cores", Value::Null);
        return Value::Obj(out);
    }
    let delta = |a: &Value, b: &Value, k: &str| a.get(k).to_number() - b.get(k).to_number();
    let cpu = cpu_util(delta(cur, prev, "total"), delta(cur, prev, "idle"));
    let cores = match (prev.get("cores").as_arr(), cur.get("cores").as_arr()) {
        (Some(p), Some(c)) if p.len() == c.len() => Value::Arr(
            c.iter()
                .zip(p)
                .map(|(c, p)| {
                    Value::Num(cpu_util(delta(c, p, "total"), delta(c, p, "idle")).unwrap_or(0.0))
                })
                .collect(),
        ),
        _ => Value::Null,
    };
    out.set(
        "cpu",
        match cpu {
            Some(c) => Value::Num(pyround(c * 100.0)),
            None => Value::Null,
        },
    );
    out.set("cores", cores);
    Value::Obj(out)
}

/// Each core's cumulative `{ total, idle }` and the wall clock they were read at, or null.
fn cpu_sample<H: Host + ?Sized>(host: &mut H) -> Value {
    let cores = match host.live("sys.cpu", &Value::Undefined) {
        Ok(Value::Arr(a)) => a
            .iter()
            .map(|c| {
                let mut o = Obj::new();
                o.set("total", c.get("total").clone());
                o.set("idle", c.get("idle").clone());
                Value::Obj(o)
            })
            .collect(),
        _ => return Value::Null,
    };
    let now = host
        .live("clock.wall", &Value::Undefined)
        .map(|v| v.to_number())
        .unwrap_or(f64::NAN);
    let mut o = Obj::new();
    o.set("now", Value::Num(now));
    o.set("cores", Value::Arr(cores));
    Value::Obj(o)
}

fn cpu_metrics<H: Host + ?Sized>(host: &mut H) -> Result<Value, String> {
    let sample = observe(host, "sys.cpu", |h| Ok(cpu_sample(h)))?;
    if !sample.truthy() {
        let mut o = Obj::new();
        o.set("cpu", Value::Null);
        o.set("cores", Value::Null);
        return Ok(Value::Obj(o));
    }
    let now = sample.get("now").to_number();
    let cores = sample.get("cores").clone();
    let (mut total, mut idle) = (0.0, 0.0);
    for c in cores.as_arr().map(Vec::as_slice).unwrap_or(&[]) {
        total += c.get("total").to_number();
        idle += c.get("idle").to_number();
    }
    let mut cur = Obj::new();
    cur.set("ts", Value::Num(now));
    cur.set("total", Value::Num(total));
    cur.set("idle", Value::Num(idle));
    cur.set("cores", cores);
    let cur = Value::Obj(cur);
    let rt = runtime_dir(host);
    let cache = host.paths().join(&[&rt, &format!("{FILE_PREFIX}cpu.json")]);
    let prev = match host.read_text(&cache).ok().map(|t| json_parse(&t)) {
        Some(Ok(v)) => v,
        _ => Value::Null,
    };
    // Windows updates the CPU times only on the ~15.6 ms scheduler tick, so a per-core delta over
    // a sub-second interval is mostly tick quantisation. The bar refreshes on every action, often
    // milliseconds apart, so the values are computed again only once the collect interval has
    // passed, holding the last result (and the old snapshot) in between.
    if !should_sample_cpu(&prev, now, collect_ms(host)) {
        return Ok(prev.get("result").clone());
    }
    let result = cpu_deltas(&prev, &cur);
    let mut kept = spread(&cur);
    kept.set("result", result.clone());
    if let Some(text) = json_stringify(&Value::Obj(kept), "") {
        let _ = host.write(&cache, text.as_bytes());
    }
    Ok(result)
}

/// The system values. `cwd` is the session's working directory (the disk reading's).
pub fn sys_values<H: Host + ?Sized>(host: &mut H, cwd: &Value, now: f64) -> Result<Obj, String> {
    let mut v = Obj::new();
    let ram = observe(host, "sys.ram", |h| Ok(ram_percent(h)))?;
    if !matches!(ram, Value::Null) {
        v.set("sys.ram", ram);
    }
    let cpu = cpu_metrics(host)?;
    if !matches!(cpu.get("cpu"), Value::Null) {
        v.set("sys.cpu", cpu.get("cpu").clone());
    }
    if cpu.get("cores").truthy() {
        v.set("sys.cores", cpu.get("cores").clone());
    }
    let dir = if cwd.truthy() {
        cwd.clone()
    } else {
        Value::Undefined
    };
    let disk = observe(host, "sys.disk", |h| {
        Ok(match h.live("sys.disk", &dir) {
            Ok(d) => {
                let mut o = Obj::new();
                o.set("blocks", d.get("blocks").clone());
                o.set("bfree", d.get("bfree").clone());
                Value::Obj(o)
            }
            Err(_) => Value::Null,
        })
    })?;
    if disk.truthy() {
        let (blocks, bfree) = (
            disk.get("blocks").to_number(),
            disk.get("bfree").to_number(),
        );
        v.set(
            "sys.disk",
            Value::Num(pyround(((blocks - bfree) / blocks) * 100.0)),
        );
    }
    // The local time of day in seconds since midnight: the formatter needs no time zone, and the
    // hour a conversation asks for is this divided by 3600.
    let clock = observe(host, "sys.clock", |h| h.live("sys.clock", &Value::Num(now)))?;
    v.set("sys.clock", clock);
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metrics::testhost::MemHost;
    use crate::obj;

    fn core(total: f64, idle: f64) -> Value {
        obj! { "total" => total, "idle" => idle }
    }

    fn snapshot(total: f64, idle: f64, cores: Option<Vec<Value>>) -> Value {
        let mut o = Obj::new();
        o.set("total", Value::Num(total));
        o.set("idle", Value::Num(idle));
        if let Some(c) = cores {
            o.set("cores", Value::Arr(c));
        }
        Value::Obj(o)
    }

    fn cores_of(r: &Value) -> Vec<f64> {
        r.get("cores")
            .as_arr()
            .unwrap()
            .iter()
            .map(|c| c.as_num().unwrap())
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
        assert_eq!(r.get("cpu").as_num(), Some(75.0));

        // A cold start gives nothing.
        let r = cpu_deltas(
            &Value::Null,
            &snapshot(100.0, 50.0, Some(vec![core(100.0, 50.0)])),
        );
        assert!(matches!(r.get("cpu"), Value::Null) && matches!(r.get("cores"), Value::Null));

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
        assert!(matches!(r.get("cores"), Value::Null));
        assert_eq!(r.get("cpu").as_num(), Some(75.0));
    }

    #[test]
    fn the_sample_is_held_for_the_collect_interval() {
        let now = 10000.0;
        let kept = |ts: f64, result: Value| obj! { "ts" => ts, "result" => result };
        assert!(should_sample_cpu(&Value::Null, now, CPU_MIN_MS));
        assert!(!should_sample_cpu(
            &kept(now - 500.0, obj! { "cpu" => 1.0 }),
            now,
            CPU_MIN_MS
        ));
        assert!(should_sample_cpu(
            &kept(now - 2000.0, obj! { "cpu" => 1.0 }),
            now,
            CPU_MIN_MS
        ));
        assert!(should_sample_cpu(
            &kept(now - 500.0, Value::Null),
            now,
            CPU_MIN_MS
        ));
        let legacy = obj! { "total" => 1.0, "idle" => 1.0, "cores" => Value::Arr(vec![]) };
        assert!(should_sample_cpu(&legacy, now, CPU_MIN_MS));
    }

    #[test]
    fn the_machine_readings_become_values() {
        let mut h = MemHost::new();
        let live = |h: &mut MemHost, name: &str, v: Value| {
            h.live.entry(name.to_string()).or_default().push_back(v);
        };
        live(&mut h, "sys.ram", obj! { "free" => 25.0, "total" => 100.0 });
        live(&mut h, "sys.cpu", Value::Arr(vec![core(1000.0, 500.0)]));
        live(
            &mut h,
            "sys.disk",
            obj! { "blocks" => 1000.0, "bfree" => 390.0 },
        );
        live(&mut h, "sys.clock", Value::Num(9000.0));
        let v = sys_values(&mut h, &Value::str("/work"), 1.0).unwrap();
        assert_eq!(v.at("sys.ram").as_num(), Some(75.0));
        assert!(
            !v.has("sys.cpu"),
            "the first sample has nothing to compare with"
        );
        assert_eq!(v.at("sys.disk").as_num(), Some(61.0));
        assert_eq!(v.at("sys.clock").as_num(), Some(9000.0));
        // A second sample a second later gives the use in between.
        h.clock_ms += 1000.0;
        live(&mut h, "sys.cpu", Value::Arr(vec![core(2000.0, 750.0)]));
        let v = sys_values(&mut h, &Value::Undefined, 2.0).unwrap();
        assert!(
            !v.has("sys.ram") && !v.has("sys.disk"),
            "no reading, no value"
        );
        assert_eq!(v.at("sys.cpu").as_num(), Some(75.0));
        assert_eq!(
            crate::js::json_stringify(v.at("sys.cores"), "").unwrap(),
            "[0.75]"
        );
    }
}
