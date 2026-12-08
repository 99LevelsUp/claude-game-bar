//! The warning line: one dim line under the bar while anything needs the user's attention. Skin
//! parts that were skipped, asset packages that are missing and scripts that failed are collected
//! during the render as warnings; the line names the first cause and counts the others. A cause
//! shows for 60 seconds after it first appeared, then stays quiet while it lasts. A cause not seen
//! for more than those 60 seconds has ended: when it comes back, it is new and shows again.
//!
//! When a cause first and last appeared is kept in a store the caller owns: in memory for the
//! render daemon, for as long as it lives (each key mapped to `{ first, last }` in the given
//! object), or in a state file every render reads and rewrites.

use std::collections::HashSet;

use crate::ansi::RESET;
use crate::dirs::write_atomic;
use crate::host::{Host, observe};
use crate::js::{Obj, Value, json_parse, json_stringify};
use crate::render::WarningStore;
use crate::text::{marquee, vlen};
use crate::warning::Warning;

pub const WARNING_SECONDS: f64 = 60.0;
const DIM: &str = "\x1b[2m";

/// When a cause first and last appeared in its current run.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Sighting {
    first: f64,
    last: f64,
}

/// A cause seen at `now`: a new run when it was unknown or gone for longer than the warning
/// lasts.
fn sighting(e: Option<Sighting>, now: f64) -> Sighting {
    Sighting {
        first: match e {
            Some(e) if now - e.last <= WARNING_SECONDS => e.first,
            _ => now,
        },
        last: now,
    }
}

fn read_sighting(v: &Value) -> Option<Sighting> {
    match v {
        Value::Num(n) => Some(Sighting {
            first: *n,
            last: *n,
        }),
        Value::Obj(o) => match (o.at("first"), o.at("last")) {
            (Value::Num(first), Value::Num(last)) => Some(Sighting {
                first: *first,
                last: *last,
            }),
            _ => None,
        },
        _ => None,
    }
}

fn write_sighting(s: Sighting) -> Value {
    crate::obj! { "first" => s.first, "last" => s.last }
}

/// The store in memory: `seen` maps each key to `{ first, last }`.
fn memory_first_seen(seen: &mut Obj, keys: &[String], now: f64) -> Vec<(String, f64)> {
    for k in keys {
        let s = sighting(seen.get(k).and_then(read_sighting), now);
        seen.set(k.clone(), write_sighting(s));
    }
    keys.iter()
        .map(|k| {
            let first = seen.get(k).and_then(read_sighting).map_or(now, |s| s.first);
            (k.clone(), first)
        })
        .collect()
}

/// The store in a file. The file maps each key to { first, last }. A file written before causes
/// could end maps a key to the time it was first seen; that time is read as both. A file that
/// cannot be read or does not parse counts as nothing seen yet; one that cannot be written leaves
/// every cause new on the next render, never the line missing. Causes not seen for longer than the
/// warning lasts are left out when the file is written, so it holds only what is current.
fn file_first_seen(
    host: &mut dyn Host,
    file: &str,
    keys: &[String],
    now: f64,
) -> Vec<(String, f64)> {
    // Entries in the order they were first set, as JavaScript keeps a prototype-less object's keys.
    let mut seen = Obj::new();
    if let Ok(text) = host.read_text(file)
        && let Ok(Value::Obj(data)) = json_parse(&text)
    {
        for (k, v) in data.entries() {
            if let Some(s) = read_sighting(v) {
                seen.set(k.clone(), write_sighting(s));
            }
        }
    }
    for k in keys {
        let s = sighting(seen.get(k).and_then(read_sighting), now);
        seen.set(k.clone(), write_sighting(s));
    }
    let current: Obj = seen
        .entries()
        .into_iter()
        .filter(|(_, v)| read_sighting(v).is_some_and(|s| now - s.last <= WARNING_SECONDS))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if let Some(text) = json_stringify(&Value::Obj(current), "") {
        // Shown again as new next time when it cannot be written.
        let _ = write_atomic(host, file, &text);
    }
    keys.iter()
        .map(|k| {
            let first = seen.get(k).and_then(read_sighting).map_or(now, |s| s.first);
            (k.clone(), first)
        })
        .collect()
}

/// The warning line for this render's `warnings`, or None when no cause is younger than 60
/// seconds. `now` is in seconds; `width` the terminal's columns, the line clipped with an ellipsis
/// to fit. Err when a replayed read of the in-memory store failed (the render fails, as 3.x's
/// threw).
pub fn warning_line(
    host: &mut dyn Host,
    warnings: &[Warning],
    store: &mut WarningStore,
    now: f64,
    width: f64,
) -> Result<Option<String>, String> {
    let mut unique: Vec<&Warning> = Vec::new();
    let mut keys = HashSet::new();
    for w in warnings {
        if keys.insert(w.key.clone()) {
            unique.push(w);
        }
    }
    if unique.is_empty() {
        return Ok(None);
    }
    let ks: Vec<String> = unique.iter().map(|w| w.key.clone()).collect();
    // A store in memory lives as long as its process: a recorded render keeps its answer; a store
    // in a file is a state file of its own.
    let first: Vec<(String, f64)> = match store {
        WarningStore::File(file) => {
            let file = file.clone();
            file_first_seen(host, &file, &ks, now)
        }
        WarningStore::Memory(seen) => {
            let v = observe(host, "warnings", |_| {
                let pairs = memory_first_seen(seen, &ks, now);
                Ok(Value::Arr(
                    pairs
                        .into_iter()
                        .map(|(k, f)| Value::Arr(vec![Value::Str(k), Value::Num(f)]))
                        .collect(),
                ))
            })?;
            v.as_arr()
                .map(|a| {
                    a.iter()
                        .map(|p| (p.idx(0).to_js_string(), p.idx(1).to_number()))
                        .collect()
                })
                .unwrap_or_default()
        }
    };
    let first_of = |k: &str| {
        // `new Map(pairs).get(k)`: the last pair with the key wins.
        first
            .iter()
            .rev()
            .find(|(x, _)| x == k)
            .map_or(f64::NAN, |(_, f)| *f)
    };
    let young: Vec<&&Warning> = unique
        .iter()
        .filter(|w| now - first_of(&w.key) < WARNING_SECONDS)
        .collect();
    let Some(head) = young.first() else {
        return Ok(None);
    };
    let more = if young.len() > 1 {
        format!(" (+{} more)", young.len() - 1)
    } else {
        String::new()
    };
    let text = format!("gamebar: {}{more}", head.message);
    let shown = if vlen(&text) as f64 <= width {
        text
    } else {
        marquee(&text, width as i64, 0.0, "clip")
    };
    Ok(Some(format!("{DIM}{shown}{RESET}")))
}

/// `makeWarning`: a warning with no skin or element.
pub fn make_warning(
    key: impl Into<String>,
    cause: &str,
    subject: Option<&str>,
    message: impl Into<String>,
) -> Warning {
    Warning {
        key: key.into(),
        cause: cause.into(),
        skin: None,
        element: None,
        subject: subject.map(String::from),
        message: message.into(),
    }
}
