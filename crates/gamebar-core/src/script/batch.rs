//! The script host in 4.0: answers the script pass's `scripts.run` read (see
//! `crate::skin::scripts`) from the scripts' data forms, with no script VM.
//!
//! It gives the results 3.x's script host gives for the same batch (`src/platform/scripts/host.js`
//! and `worker.js`), one per call, in order:
//!
//! - a call that returns: `{ status: "ok", output }`, its input and output each passed through
//!   JSON as 3.x passes them to and from its worker (an Infinity arrives as null, a key whose
//!   value is undefined is left out);
//! - a call that fails (no data form next to the script, a data form that cannot be read or does
//!   not parse, an entry the program does not define): `{ status: "error", message }`, and the
//!   script is off until its data form or its skin changes;
//! - a call that runs past its budget: `{ status: "timeout", message, retryMs, streak }`, and the
//!   script is off for a cooldown of 2 s, doubling with each timeout in a row up to 10 min; a call
//!   that returns ends the streak;
//! - a script that is off: `{ status: "disabled", message }`, with `cooling` and `streak` while it
//!   cools down after a timeout; a script that failed earlier in the same batch is off too;
//! - a call not started before the batch's deadline (plus 3.x's grace) has passed:
//!   `{ status: "skipped" }`, and nothing is turned off.
//!
//! Every message starts with the script's file and ": ", which the script pass strips. The data
//! engine cannot be stopped in the middle of a call as 3.x's vm timeout stops a script: a call is
//! timed with the host's clock and one that took longer than its budget is reported as stopped,
//! its output dropped. Only the run is timed: a data form is read and parsed before, and kept
//! until it changes, as 3.x's worker keeps a loaded script and its vm timeout does not cover
//! reading and compiling one. The clock is given, as 3.x's script host takes its `now`, so a
//! replay or a test can fix it.

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use super::{Entry, SkinScript, data_form_path, load};
use crate::host::Host;
use crate::js::{Value, json_parse, json_stringify, num_to_string};
use crate::skin::scripts::CALL_BUDGET_MS;

/// The first cooldown of a script that ran past its budget, in milliseconds.
pub const FIRST_COOLDOWN_MS: f64 = 2_000.0;
/// The longest cooldown, in milliseconds.
const COOLDOWN_MAX_MS: f64 = 600_000.0;
/// How far past a batch's deadline calls still start, in milliseconds (3.x's `graceMs`).
const GRACE_MS: f64 = 40.0;

/// Why a script is off.
#[derive(Clone, Debug)]
enum Off {
    /// Failed: off until its data form's stamp changes.
    Error,
    /// Ran past its budget `streak` times in a row: off until `until` (ms on the clock).
    Timeout { streak: u32, until: f64 },
}

#[derive(Clone, Debug)]
struct OffEntry {
    /// The data form's stamp when the script failed.
    stamp: String,
    off: Off,
}

/// Runs script batches from data forms, keeping which scripts are off between batches as 3.x's
/// script host keeps them for the life of its process.
pub struct ScriptRunner {
    /// The clock cooldowns and calls are measured on, in milliseconds; monotonic.
    clock: Box<dyn FnMut() -> f64>,
    /// By skin and script: the scripts that failed or ran late, and since when.
    disabled: HashMap<String, OffEntry>,
    /// By data form path: the programs loaded, with the stamp each was loaded at, so a data form
    /// is read and parsed again only when it changes, as 3.x's worker keeps its loaded scripts.
    programs: HashMap<String, (String, Rc<dyn SkinScript>)>,
}

fn key_of(script: &str, skin: &str) -> String {
    format!("{skin}\n{script}")
}

/// The stamp of a script's program, its data form: `<size>:<mtime ms>`, or "missing".
fn stamp<H: Host + ?Sized>(host: &mut H, script: &str) -> String {
    match data_form_path(script).map(|f| host.stat(&f)) {
        Some(Ok(st)) => format!(
            "{}:{}",
            num_to_string(st.size as f64),
            num_to_string(st.mtime_ms)
        ),
        _ => "missing".into(),
    }
}

/// A value passed through JSON as 3.x passes it to and from its worker (`undefined` as null).
fn through_json(v: &Value) -> Value {
    let text = json_stringify(v, "").unwrap_or_else(|| "null".into());
    json_parse(&text).unwrap_or(Value::Null)
}

fn disabled_result(script: &str) -> Value {
    crate::obj! {
        "status" => "disabled",
        "message" => format!("{script}: disabled after an earlier failure"),
    }
}

/// What a call returned or why it failed, before the host's bookkeeping.
enum Ran {
    Ok(Value),
    Error(String),
    Timeout,
}

impl ScriptRunner {
    /// A runner on `clock`, the milliseconds of a monotonic clock.
    pub fn new(clock: impl FnMut() -> f64 + 'static) -> ScriptRunner {
        ScriptRunner {
            clock: Box::new(clock),
            disabled: HashMap::new(),
            programs: HashMap::new(),
        }
    }

    /// The entry that keeps a script off right now, or None. An entry whose data form changed is
    /// dropped; a timeout whose cooldown is over stays, so the next timeout knows its streak.
    fn off_entry<H: Host + ?Sized>(
        &mut self,
        host: &mut H,
        script: &str,
        skin: &str,
    ) -> Option<OffEntry> {
        let key = key_of(script, skin);
        let e = self.disabled.get(&key)?.clone();
        if e.stamp != stamp(host, script) {
            self.disabled.remove(&key);
            return None;
        }
        match e.off {
            Off::Error => Some(e),
            Off::Timeout { until, .. } if (self.clock)() < until => Some(e),
            Off::Timeout { .. } => None,
        }
    }

    /// Turns a script that failed off until its data form's stamp, `st`, changes.
    fn disable_error(&mut self, script: &str, skin: &str, st: String) {
        self.disabled.insert(
            key_of(script, skin),
            OffEntry {
                stamp: st,
                off: Off::Error,
            },
        );
    }

    /// Turns a script that ran past its budget off for a cooldown; `st` is its data form's stamp.
    /// Returns the cooldown and the timeouts in a row.
    fn disable_timeout(&mut self, script: &str, skin: &str, st: String) -> (f64, u32) {
        let key = key_of(script, skin);
        let streak = match self.disabled.get(&key) {
            Some(OffEntry {
                stamp,
                off: Off::Timeout { streak, .. },
            }) if *stamp == st => streak + 1,
            _ => 1,
        };
        let ms = (FIRST_COOLDOWN_MS * 2f64.powi(streak as i32 - 1)).min(COOLDOWN_MAX_MS);
        let until = (self.clock)() + ms;
        self.disabled.insert(
            key,
            OffEntry {
                stamp: st,
                off: Off::Timeout { streak, until },
            },
        );
        (ms, streak)
    }

    /// What a call to a script that is off returns.
    fn off_result(&mut self, script: &str, e: &OffEntry) -> Value {
        match e.off {
            Off::Error => disabled_result(script),
            Off::Timeout { streak, until } => {
                let s = ((until - (self.clock)()) / 1000.0).ceil().max(1.0);
                crate::obj! {
                    "status" => "disabled",
                    "cooling" => true,
                    "streak" => streak as f64,
                    "message" => format!(
                        "{script}: stopped after running past its budget; retried in {} s",
                        num_to_string(s)
                    ),
                }
            }
        }
    }

    /// The script's program: the one loaded before when its data form's stamp is still `st`, else
    /// read and parsed now (and kept when it parses), or why it cannot be loaded. A data form that
    /// is missing, unreadable or does not parse is read again on the next call, as 3.x's worker
    /// keeps only a script that loaded.
    fn program<H: Host + ?Sized>(
        &mut self,
        host: &mut H,
        script: &str,
        st: &str,
    ) -> Result<Rc<dyn SkinScript>, String> {
        let Some(form) = data_form_path(script) else {
            return Err("cannot load: only a .js script has a data form".into());
        };
        if let Some((kept, program)) = self.programs.get(&form)
            && kept == st
        {
            return Ok(program.clone());
        }
        self.programs.remove(&form);
        match load(host, script) {
            None => Err(format!(
                "cannot load: there is no data form {form} next to it"
            )),
            Some(Err(e)) => Err(format!("cannot load: {e}")),
            Some(Ok(program)) => {
                let program: Rc<dyn SkinScript> = Rc::from(program);
                if st != "missing" {
                    self.programs.insert(form, (st.to_owned(), program.clone()));
                }
                Ok(program)
            }
        }
    }

    /// Runs one call from the script's data form, whose stamp is `st`, and times it. Reading and
    /// parsing the data form is not timed, as 3.x's vm timeout does not cover reading and
    /// compiling a script; only the run is.
    fn run_call<H: Host + ?Sized>(
        &mut self,
        host: &mut H,
        script: &str,
        st: &str,
        f: &str,
        input: &Value,
    ) -> Ran {
        let program = self.program(host, script, st);
        let start = (self.clock)();
        let ran = match program {
            Err(e) => Err(e),
            Ok(program) => match Entry::from_name(f).filter(|&e| program.defines(e)) {
                None => Err(format!("the script defines no function {f}()")),
                Some(entry) => program.call(
                    entry,
                    &through_json(input),
                    Duration::from_millis(CALL_BUDGET_MS as u64),
                ),
            },
        };
        if (self.clock)() - start > CALL_BUDGET_MS {
            return Ran::Timeout;
        }
        match ran {
            Ok(outcome) => Ran::Ok(through_json(&outcome.output)),
            Err(e) => Ran::Error(e),
        }
    }

    /// Answers one `scripts.run` read: `request` is `{ calls, deadlineMs }` as the script pass
    /// sends it, and the answer one result per call, in order. Data forms are read through `host`,
    /// so a replayed case and the live bar read them alike. Err where 3.x's host throws (`calls`
    /// is not a list).
    pub fn run_batch<H: Host + ?Sized>(
        &mut self,
        host: &mut H,
        request: &Value,
    ) -> Result<Value, String> {
        let calls = request
            .get("calls")
            .as_arr()
            .ok_or("calls.forEach is not a function")?;
        let mut out: Vec<Option<Value>> = vec![None; calls.len()];
        // The calls to run: index, script and skin.
        let mut send: Vec<(usize, String, String)> = Vec::new();
        for (i, c) in calls.iter().enumerate() {
            let script = c.get("script").to_js_string();
            let skin = skin_of(c);
            match self.off_entry(host, &script, &skin) {
                Some(e) => out[i] = Some(self.off_result(&script, &e)),
                None => send.push((i, script, skin)),
            }
        }
        let deadline = match request.get("deadlineMs") {
            Value::Num(n) => *n,
            _ => CALL_BUDGET_MS * send.len() as f64,
        };
        let start = (self.clock)();
        // The scripts that failed in this batch: their later calls are not run.
        let mut failed: Vec<String> = Vec::new();
        for (i, script, skin) in send {
            if (self.clock)() - start > deadline + GRACE_MS {
                // Cut short by the deadline, not by the script: nothing is turned off.
                break;
            }
            let c = &calls[i];
            if failed.contains(&script) {
                out[i] = Some(disabled_result(&script));
                continue;
            }
            let f = match c.get("fn") {
                v if v.truthy() => v.to_js_string(),
                _ => "render".into(),
            };
            let st = stamp(host, &script);
            let res = match self.run_call(host, &script, &st, &f, c.get("input")) {
                Ran::Ok(output) => {
                    let key = key_of(&script, &skin);
                    if matches!(
                        self.disabled.get(&key),
                        Some(OffEntry {
                            off: Off::Timeout { .. },
                            ..
                        })
                    ) {
                        self.disabled.remove(&key);
                    }
                    crate::obj! { "status" => "ok", "output" => output }
                }
                Ran::Error(message) => {
                    failed.push(script.clone());
                    self.disable_error(&script, &skin, st);
                    crate::obj! {
                        "status" => "error",
                        "message" => format!("{script}: Error: {message}"),
                    }
                }
                Ran::Timeout => {
                    failed.push(script.clone());
                    let (retry, streak) = self.disable_timeout(&script, &skin, st);
                    crate::obj! {
                        "status" => "timeout",
                        "message" => format!(
                            "{script}: ran past its {} ms budget and was stopped",
                            num_to_string(CALL_BUDGET_MS)
                        ),
                        "retryMs" => retry,
                        "streak" => streak as f64,
                    }
                }
            };
            out[i] = Some(res);
        }
        Ok(Value::Arr(
            out.into_iter()
                .map(|r| r.unwrap_or_else(|| crate::obj! { "status" => "skipped" }))
                .collect(),
        ))
    }
}

/// A call's skin key; 3.x keys a call without one by "".
fn skin_of(c: &Value) -> String {
    match c.get("skin") {
        v if v.is_nullish() => String::new(),
        v => v.to_js_string(),
    }
}
