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
//! - a batch still running when its deadline plus 3.x's 40 ms grace has passed is cut: every call
//!   sent in it is `{ status: "skipped" }`, the ones that ran included, as 3.x's worker posts its
//!   results only when the batch ends and the host stops waiting for them. The calls that ran in
//!   a cut batch still count, as 3.x's host reads their late reply at the next batch: before that
//!   batch decides which scripts are off, a failure among them turns its script off and a return
//!   ends its timeout streak. A call started after the cut is not run. When the call running at
//!   the cut is already past its own budget, the cut moves once, as 3.x's host waits once more,
//!   to that call's start plus its budget, the grace and 1 ms: the call is the timeout, and the
//!   calls after it run and give their results if the batch ends by then, else the batch is cut
//!   there. Should that call itself still be running at the moved cut, 3.x pins a hang on it and
//!   restarts its worker; that is not modelled, as the data engine's call stops within an
//!   expression of its budget: such a call is the timeout and the calls after it are skipped.
//!
//! Every message starts with the script's file and ": ", which the script pass strips. A call is
//! timed with the host's clock and one that took longer than its budget is reported as stopped,
//! its output dropped. 3.x's vm timeout stops a script at its budget; the data engine instead
//! asks the host's clock as it goes: a frame or select call does a fixed amount of work, and a
//! conversation library call stops after the expression during which it ran past its budget
//! (`SkinScript::call`), so no call runs far past it. Only the run is timed: a data form is read
//! and parsed before, and kept until it changes, as 3.x's worker keeps a loaded script and its vm
//! timeout does not cover reading and compiling one. The clock is given, as 3.x's script host takes its `now`, so a
//! replay or a test can fix it; a test that wraps each loaded program
//! ([`ScriptRunner::wrap_programs`]) can move the clock while a call runs, as time passes in 3.x.

use std::collections::HashMap;
use std::rc::Rc;

use super::{Entry, SkinScript, data_form_path, load};
use crate::host::Host;
use crate::js::{Value, json_parse, json_stringify, num_to_string};
use crate::skin::scripts::CALL_BUDGET_MS;

/// The first cooldown of a script that ran past its budget, in milliseconds.
pub const FIRST_COOLDOWN_MS: f64 = 2_000.0;
/// The longest cooldown, in milliseconds.
const COOLDOWN_MAX_MS: f64 = 600_000.0;
/// How far past a batch's deadline 3.x's host still waits for it, in milliseconds (`graceMs`).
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
    /// What every program loaded runs through before it is kept ([`ScriptRunner::wrap_programs`]).
    wrap: Option<Wrap>,
    /// The calls that ran in a batch cut at its deadline: script, skin and how each ended, which
    /// count at the next batch as 3.x's host reads a cut batch's late reply then.
    pending: Vec<(String, String, Ended)>,
}

type Wrap = Box<dyn Fn(Rc<dyn SkinScript>) -> Rc<dyn SkinScript>>;

/// How a call that ran ended, for the host's bookkeeping.
#[derive(Clone, Copy)]
enum Ended {
    Returned,
    Failed,
    TimedOut,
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

impl Ran {
    fn ended(&self) -> Ended {
        match self {
            Ran::Ok(_) => Ended::Returned,
            Ran::Error(_) => Ended::Failed,
            Ran::Timeout => Ended::TimedOut,
        }
    }
}

impl ScriptRunner {
    /// A runner on `clock`, the milliseconds of a monotonic clock.
    pub fn new(clock: impl FnMut() -> f64 + 'static) -> ScriptRunner {
        ScriptRunner {
            clock: Box::new(clock),
            disabled: HashMap::new(),
            programs: HashMap::new(),
            wrap: None,
            pending: Vec::new(),
        }
    }

    /// The runner with every program it loads passed through `wrap` before it is kept and
    /// called: a test times calls with it, moving its clock while a call runs as time passes
    /// during a call in 3.x.
    pub fn wrap_programs(
        mut self,
        wrap: impl Fn(Rc<dyn SkinScript>) -> Rc<dyn SkinScript> + 'static,
    ) -> ScriptRunner {
        self.wrap = Some(Box::new(wrap));
        self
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

    /// The host's bookkeeping for a call that ran, as 3.x's host does when it reads the reply: a
    /// call that returned ends its script's timeout streak, one that failed turns its script off
    /// until its data form changes, one that ran late turns it off for a cooldown. The data form's
    /// stamp and the clock are read now, as 3.x reads them then. Returns a timeout's cooldown and
    /// streak.
    fn settle<H: Host + ?Sized>(
        &mut self,
        host: &mut H,
        script: &str,
        skin: &str,
        ended: Ended,
    ) -> Option<(f64, u32)> {
        match ended {
            Ended::Returned => {
                let key = key_of(script, skin);
                if matches!(
                    self.disabled.get(&key),
                    Some(OffEntry {
                        off: Off::Timeout { .. },
                        ..
                    })
                ) {
                    self.disabled.remove(&key);
                }
                None
            }
            Ended::Failed => {
                let st = stamp(host, script);
                self.disable_error(script, skin, st);
                None
            }
            Ended::TimedOut => {
                let st = stamp(host, script);
                Some(self.disable_timeout(script, skin, st))
            }
        }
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
                let mut program: Rc<dyn SkinScript> = Rc::from(program);
                if let Some(wrap) = &self.wrap {
                    program = wrap(program);
                }
                if st != "missing" {
                    self.programs.insert(form, (st.to_owned(), program.clone()));
                }
                Ok(program)
            }
        }
    }

    /// Runs one call from the script's data form, whose stamp is `st`, and times it. Reading and
    /// parsing the data form is not timed, as 3.x's vm timeout does not cover reading and
    /// compiling a script; only the run is. The engine is told when the call has run past its
    /// budget on this runner's clock, the clock that then reports the call as a timeout, so an
    /// engine that stops itself early is always a timeout here and never a failure.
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
        let clock = &mut self.clock;
        let ran = match program {
            Err(e) => Err(e),
            Ok(program) => match Entry::from_name(f).filter(|&e| program.defines(e)) {
                None => Err(format!("the script defines no function {f}()")),
                Some(entry) => program.call(entry, &through_json(input), &mut || {
                    clock() - start > CALL_BUDGET_MS
                }),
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
        // A batch cut before this one ran calls whose outcome counts now, before any script is
        // checked, as 3.x's host reads the late reply first.
        for (script, skin, ended) in std::mem::take(&mut self.pending) {
            self.settle(host, &script, &skin, ended);
        }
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
        // The time the batch is cut at, if it is still running then (3.x's deadline plus grace).
        let mut cut_at = start + deadline + GRACE_MS;
        // The call (its place in `ran`) the cut was moved for, once it has been.
        let mut moved_for: Option<usize> = None;
        // The scripts that failed in this batch: their later calls are not run.
        let mut failed: Vec<String> = Vec::new();
        // The calls that ran, in order: index, script, skin and what each gave.
        let mut ran: Vec<(usize, String, String, Ran)> = Vec::new();
        for &(i, ref script, ref skin) in &send {
            if (self.clock)() > cut_at {
                // 3.x's worker starts no call once the host has given up on the batch.
                break;
            }
            let c = &calls[i];
            if failed.contains(script) {
                out[i] = Some(disabled_result(script));
                continue;
            }
            let f = match c.get("fn") {
                v if v.truthy() => v.to_js_string(),
                _ => "render".into(),
            };
            let st = stamp(host, script);
            let call_start = (self.clock)();
            let r = self.run_call(host, script, &st, &f, c.get("input"));
            if !matches!(r, Ran::Ok(_)) {
                failed.push(script.clone());
            }
            ran.push((i, script.clone(), skin.clone(), r));
            // Still running at the cut, in a call already past its own budget then: 3.x's host
            // waits once more, until that call's start plus its budget, the grace and 1 ms. By
            // then its vm timeout has stopped the call, and the calls after it run meanwhile.
            if moved_for.is_none()
                && (self.clock)() > cut_at
                && cut_at - call_start > CALL_BUDGET_MS
            {
                cut_at = call_start + CALL_BUDGET_MS + GRACE_MS + 1.0;
                moved_for = Some(ran.len() - 1);
            }
        }
        // Still running at the cut: 3.x's host stops waiting and every call sent is skipped; what
        // the calls gave counts at the next batch, when 3.x reads the late reply. The one
        // exception is the call the cut was moved for, still running at the moved cut, past its
        // budget plus the grace: 3.x pins that hang on it, restarts its worker and skips the rest.
        // The data engine's call cannot run that long (it stops within an expression of its
        // budget), so here that call is the timeout and the calls after it are skipped.
        let hung = moved_for.is_some_and(|m| m + 1 == ran.len());
        if (self.clock)() > cut_at && !hung {
            self.pending = std::mem::take(&mut ran)
                .into_iter()
                .map(|(_, script, skin, r)| (script, skin, r.ended()))
                .collect();
            for &(i, ..) in &send {
                out[i] = None;
            }
        }
        for (i, script, skin, r) in ran {
            let settled = self.settle(host, &script, &skin, r.ended());
            out[i] = Some(match r {
                Ran::Ok(output) => crate::obj! { "status" => "ok", "output" => output },
                Ran::Error(message) => crate::obj! {
                    "status" => "error",
                    "message" => format!("{script}: Error: {message}"),
                },
                Ran::Timeout => {
                    let (retry, streak) = settled.expect("a timeout's cooldown");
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
            });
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
