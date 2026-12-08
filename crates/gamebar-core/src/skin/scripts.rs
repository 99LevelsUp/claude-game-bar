//! Scripts in the render pass: after the fit, every drawn node that names a script is run, all of a
//! session's scripts in one batch through the script host, and what they return changes how those
//! nodes look before they are drawn. A script never changes a node's size: every node is drawn at
//! the columns and rows the fit gave it, and what a script makes wider is cut there.
//!
//! A node is known by its placement path (`bar/tall/left-side/usage`): an element placed in several
//! places (a switch's cases share their boxes) has its own state and output in each. Scripts see
//! the element ids of their children, so a script finds a slot by the id the skin gives it.
//!
//! Where a script comes from. A path the skin writes is read from the skin's own folder (a user
//! skin's folder, a bundled skin's game folder); one that leads outside it is refused with a warning
//! and never run. A reference to a game's asset (`<game>:<path>`) is found by the render's asset
//! lookups; while it cannot be found the node draws its default, and the missing asset is the
//! asset store's to report.
//!
//! What a script gets, as the argument of its `render(input)`:
//!   value     its node's metric value, raw as the catalogue gives it (null without a metric, and
//!             null while the session does not report it)
//!   standIn   null while the value is the metric's own; "zero" or "full" while the session does
//!             not report the metric and the node draws a stand-in in its place (its `empty`)
//!   metric    the metric id, or null
//!   params    its node's parameters for this render
//!   reaction  the session's game-neutral reaction; it travels as JSON, so an age that is Infinity
//!             arrives as null
//!   now       the time in seconds; `tick` the render tick
//!   width     the columns the fit gave the node; `rows` its rows
//!   children  a container's drawn children: [{ id, metric, value, standIn, width }], in order
//!   state     what the script returned as `state` the last time it ran for this node in this
//!             session ({} the first time, and again whenever the skin or the script changes)
//!
//! What it returns (anything else is ignored):
//!   frame     the frame a sprite draws, by name
//!   selected  the cells a grid selects: one index among `children`, or a list of indices or ids
//!   params    parameters drawn instead of the skin's this render
//!   state     kept for the next run
//!
//! A chat's conversation libraries run in the same batch: each library's `conversations(facts)`
//! gets the session's facts, and what the libraries return reaches the chat as `conversations`, in
//! the order the skin names them. A library that fails is left out of the chat, with a warning
//! naming it.
//!
//! A script that throws leaves its node on its default look and puts a warning under the bar, and
//! the host keeps it off until its file or its skin changes. A script that runs past its budget
//! does the same, but the host keeps it off only for a cooldown and then tries it again; the
//! warning says so, under the same key. The first time in a row a script runs late is most likely
//! the machine stalling, not the script: its node keeps its last output (`HOLD_LAST_S`) and no
//! warning shows. When the pass has no time left for a session, that session's nodes keep their
//! last output the same way, nothing turned off.
//!
//! The script host that runs the code is the binary's; in 4.0 it is
//! `crate::script::batch::ScriptRunner`, which runs the scripts' data forms. The core reaches it
//! through three outside reads, each recorded in a case, so a replay gets what the scripts
//! returned when it was recorded:
//!
//!   `scripts.stamp`    a file's stamp, `<size>:<mtime ms>` or "missing", from `Host::stat`
//!   `scripts.left`     the milliseconds left of the render pass the scripts get: for a session
//!                      whose state is kept between renders, the host's live read
//!                      `live("scripts.left", undefined)`, which answers a number (the host keeps
//!                      the pass and counts the time `scripts.run` spends); for a render of its
//!                      own, `PASS_BUDGET_MS` with nothing spent
//!   `scripts.results`  the batch's results, from the live read `live("scripts.run", args)`:
//!                        args     { calls, deadlineMs }
//!                        calls    [{ script, skin, input, fn? }]: the script file, the skin key
//!                                 (`<skin file>@<stamp>`), the input above (for a conversation
//!                                 library the session's facts) and `fn` "conversations" for a
//!                                 library (a script's `render` otherwise)
//!                      it answers one result per call, in order: { status: "ok", output } or
//!                      { status: "skipped" | "timeout" | "error" | "disabled", message?,
//!                      retryMs?, streak?, cooling? }. An error from the host costs the pass its
//!                      scripts: every node draws its default.

use std::cell::RefCell;
use std::collections::HashMap;

use crate::assets::{has_game_prefix, leads_outside};
use crate::chat::facts;
use crate::host::{Host, observe};
use crate::js::{Obj, Value, math_round, num_to_string};
use crate::layout::fit::{Fit, Placed};
use crate::nodes::AssetResolver;
use crate::skin::resolve::{Mode, RNode};
use crate::warning::Warning;

/// Each script call's time budget in milliseconds.
pub const CALL_BUDGET_MS: f64 = 20.0;
/// The time a render pass of its own gives its scripts, in milliseconds.
pub const PASS_BUDGET_MS: f64 = 200.0;
/// How long a script's last output stands in for a call the pass skipped (out of time, a batch cut
/// short, a host that failed), in seconds. A skipped call is no fault of the script, so its node
/// keeps looking as it did instead of falling back for one render to a default that may mean
/// something else (the DOOM mugshot's default face is the healthy one).
pub const HOLD_LAST_S: f64 = 5.0;

/// A session's script state, kept between renders: for each script node by its placement path,
/// `{ stamp, state, last, lastAt }`, in the order first stored.
#[derive(Clone, Debug, Default)]
pub struct ScriptState(pub Vec<(String, Value)>);

impl ScriptState {
    pub fn get(&self, path: &str) -> Option<&Value> {
        self.0.iter().find(|(k, _)| k == path).map(|(_, v)| v)
    }

    /// `Map.set`: a path already stored keeps its place.
    pub fn set(&mut self, path: &str, v: Value) {
        match self.0.iter_mut().find(|(k, _)| k == path) {
            Some(e) => e.1 = v,
            None => self.0.push((path.to_string(), v)),
        }
    }
}

/// Where the pass's time comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pass {
    /// A pass of this render's own.
    Own,
    /// The host's pass, shared by every session it renders.
    Shared,
}

/// What a script run gives the draw: each placement path's script output, and the warnings.
#[derive(Clone, Debug, Default)]
pub struct ScriptRun {
    pub scripts: Obj,
    pub warnings: Vec<Warning>,
}

/// The render a script pass belongs to.
pub struct ScriptOptions<'a> {
    /// The skin file, which names the scripts' warnings and keys their state.
    pub file: Option<&'a str>,
    /// The folder the skin's own script paths are read from.
    pub folder: &'a str,
    pub values: &'a Obj,
    pub reaction: &'a Value,
    pub now: f64,
    pub tick: f64,
    pub pass: Pass,
}

thread_local! {
    /// Why each failed script failed, by its warning's key, for as long as this process lives: a
    /// script the host has turned off is only reported as off, and the warning keeps naming why.
    static REASONS: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

/// Where a script reference leads.
enum Place {
    /// The file (None while a game's asset cannot be found).
    File(Option<String>),
    /// A path that leads out of the skin's folder.
    Outside,
}

fn resolve_script(
    host: &mut dyn Host,
    reference: &str,
    folder: &str,
    assets: &mut dyn AssetResolver,
) -> Place {
    if has_game_prefix(reference) {
        return Place::File(assets.resolve(host, reference).filter(|f| !f.is_empty()));
    }
    let file = host.paths().resolve(&[folder, reference]);
    if host.paths().is_absolute(reference) || leads_outside(host, folder, &file) {
        return Place::Outside;
    }
    Place::File(Some(file))
}

/// `stamp` of the script host: a file's size and modification time, or "missing".
fn stamp_live(host: &mut dyn Host, file: &str) -> Value {
    match host.stat(file) {
        Ok(st) => Value::Str(format!(
            "{}:{}",
            num_to_string(st.size as f64),
            num_to_string(st.mtime_ms)
        )),
        Err(_) => Value::str("missing"),
    }
}

/// A script late for the first time in a row: the result of the call that ran late, or of a call
/// made while that first cooldown lasts.
fn first_late(res: &Value) -> bool {
    let status = res.get("status");
    let late = status.as_str() == Some("timeout")
        || (status.as_str() == Some("disabled") && res.get("cooling").truthy());
    late && res.get("streak").strict_eq(&Value::Num(1.0))
}

/// A cooldown as the warning says it: "4 s", "2 min".
fn duration(ms: f64) -> String {
    if ms < 60_000.0 {
        format!("{} s", num_to_string(math_round(ms / 1000.0)))
    } else {
        format!("{} min", num_to_string(math_round(ms / 60_000.0)))
    }
}

/// The conversation libraries a drawn node names (a chat's), or none.
fn libraries_of(r: &RNode) -> Vec<String> {
    match r.kind.libraries(&r.p) {
        Some(Value::Arr(a)) => a.iter().map(Value::to_js_string).collect(),
        _ => Vec::new(),
    }
}

fn value_of(r: &RNode) -> Value {
    if r.stand_in.is_some() || r.mode == Mode::Blank || r.value.is_undefined() {
        Value::Null
    } else {
        r.value.clone()
    }
}

fn opt_str(s: Option<&str>) -> Value {
    s.map_or(Value::Null, Value::str)
}

/// One run of a script or a library, in the batch's order.
struct Run<'p> {
    pl: &'p Placed,
    reference: String,
    file: String,
    stamp: String,
    library: bool,
}

/// Runs the scripts of the drawn nodes of `fit` and returns what to draw. `state` is the session's
/// script state; `assets` finds a game asset's file. Err where 3.x threw (results that do not
/// match the batch).
pub fn run_scripts(
    host: &mut dyn Host,
    fit: &Fit,
    o: ScriptOptions,
    state: &mut ScriptState,
    assets: &mut dyn AssetResolver,
) -> Result<ScriptRun, String> {
    let mut warnings: Vec<Warning> = Vec::new();
    let mut nodes: Vec<&Placed> = Vec::new();
    let mut talkers: Vec<&Placed> = Vec::new();
    fn walk<'p>(
        fit: &Fit,
        pl: &'p Placed,
        nodes: &mut Vec<&'p Placed>,
        talkers: &mut Vec<&'p Placed>,
    ) {
        let r = &fit.tree.nodes[pl.r];
        if matches!(r.p.at("script"), Value::Str(s) if !s.is_empty()) {
            nodes.push(pl);
        }
        if !libraries_of(r).is_empty() {
            talkers.push(pl);
        }
        for k in &pl.kids {
            walk(fit, k, nodes, talkers);
        }
    }
    if let Some(root) = &fit.placed {
        walk(fit, root, &mut nodes, &mut talkers);
    }
    if nodes.is_empty() && talkers.is_empty() {
        return Ok(ScriptRun::default());
    }
    let node = |pl: &Placed| &fit.tree.nodes[pl.r];

    // The files' stamps (size and time), what is left of the pass and what the scripts returned
    // depend on this machine and this moment: a recorded render keeps them.
    let stamp = |host: &mut dyn Host, f: &str| -> Result<String, String> {
        observe(host, "scripts.stamp", |h| Ok(stamp_live(h, f))).map(|v| v.to_js_string())
    };
    let file_text = o.file.unwrap_or("");
    let skin_key = format!("{}@{}", o.file.unwrap_or("null"), stamp(host, file_text)?);
    let warn =
        |warnings: &mut Vec<Warning>, r: &RNode, cause: &str, subject: &str, message: String| {
            warnings.push(Warning {
                key: [file_text, &r.path, cause, subject].join("|"),
                cause: cause.to_string(),
                skin: o.file.map(String::from),
                element: Some(r.id.clone()),
                subject: Some(subject.to_string()),
                message,
            });
        };
    // The file of a script reference (a `what`), or None; one outside the skin's folder is
    // refused.
    let mut file_of = |host: &mut dyn Host,
                       warnings: &mut Vec<Warning>,
                       r: &RNode,
                       reference: &str,
                       what: &str|
     -> Option<String> {
        match resolve_script(host, reference, o.folder, assets) {
            Place::Outside => {
                warn(
                    warnings,
                    r,
                    "script-outside",
                    reference,
                    format!(
                        "{}: {what} {reference} is outside the skin's folder; not run",
                        r.id
                    ),
                );
                None
            }
            Place::File(f) => f,
        }
    };

    let mut calls: Vec<Value> = Vec::new();
    let mut runs: Vec<Run> = Vec::new();
    for &pl in &nodes {
        let r = node(pl);
        let reference = r.p.at("script").to_js_string();
        let Some(script_file) = file_of(host, &mut warnings, r, &reference, "script") else {
            continue;
        };
        let key = format!("{skin_key}|{script_file}@{}", stamp(host, &script_file)?);
        let own = match state.get(&r.path) {
            Some(kept) if kept.get("stamp").as_str() == Some(key.as_str()) => {
                kept.get("state").clone()
            }
            _ => Value::Obj(Obj::new()),
        };
        let children: Vec<Value> = pl
            .kids
            .iter()
            .map(|k| {
                let kr = node(k);
                crate::obj! {
                    "id" => kr.id.clone(),
                    "metric" => opt_str(kr.metric.as_deref()),
                    "value" => value_of(kr),
                    "standIn" => opt_str(kr.stand_in),
                    "width" => k.w,
                }
            })
            .collect();
        calls.push(crate::obj! {
            "script" => script_file.clone(),
            "skin" => skin_key.clone(),
            "input" => crate::obj! {
                "value" => value_of(r),
                "standIn" => opt_str(r.stand_in),
                "metric" => opt_str(r.metric.as_deref()),
                "params" => Value::Obj(r.p.clone()),
                "reaction" => o.reaction.clone(),
                "now" => o.now,
                "tick" => o.tick,
                "width" => pl.w,
                "rows" => pl.h,
                "children" => Value::Arr(children),
                "state" => own,
            },
        });
        runs.push(Run {
            pl,
            reference,
            file: script_file,
            stamp: key,
            library: false,
        });
    }
    // The conversation libraries of the drawn chats, in the same batch: each gets the session's
    // facts.
    let mut known: Option<Value> = None;
    for &pl in &talkers {
        let r = node(pl);
        for reference in libraries_of(r) {
            let Some(lib_file) =
                file_of(host, &mut warnings, r, &reference, "conversation library")
            else {
                continue;
            };
            let input = known
                .get_or_insert_with(|| Value::Obj(facts(o.values)))
                .clone();
            calls.push(crate::obj! {
                "script" => lib_file.clone(),
                "skin" => skin_key.clone(),
                "fn" => "conversations",
                "input" => input,
            });
            runs.push(Run {
                pl,
                reference,
                file: lib_file,
                stamp: String::new(),
                library: true,
            });
        }
    }

    let mut scripts = Obj::new();
    // What the libraries said, by the chat's placement path.
    let mut heard: Vec<(String, Vec<Value>)> = Vec::new();
    if !calls.is_empty() {
        let pass = o.pass;
        let left = observe(host, "scripts.left", |h| match pass {
            Pass::Own => Ok(Value::Num(PASS_BUDGET_MS)),
            Pass::Shared => h.live("scripts.left", &Value::Undefined),
        })?
        .to_number();
        let skipped = || {
            Value::Arr(
                calls
                    .iter()
                    .map(|_| crate::obj! { "status" => "skipped" })
                    .collect(),
            )
        };
        let mut results = skipped();
        if left > 0.0 {
            let deadline = crate::nodes::jmin(left, CALL_BUDGET_MS * calls.len() as f64);
            let args = crate::obj! {
                "calls" => Value::Arr(calls.clone()),
                "deadlineMs" => deadline,
            };
            // A host that fails costs this pass its scripts, nothing more: every node draws its
            // default, nothing is turned off and the bar is still drawn.
            results = observe(host, "scripts.results", |h| h.live("scripts.run", &args))
                .unwrap_or_else(|_| skipped());
        }
        let Some(results) = results.as_arr() else {
            return Err("results.forEach is not a function".into());
        };
        for (i, res) in results.iter().enumerate() {
            let Some(run) = runs.get(i) else {
                return Err("Cannot destructure 'runs[i]' as it is undefined.".into());
            };
            if res.is_nullish() {
                return Err(format!(
                    "Cannot read properties of {} (reading 'status')",
                    res.to_js_string()
                ));
            }
            let r = node(run.pl);
            let status = res.get("status").as_str().unwrap_or("");
            if status == "ok" && run.library {
                if res.get("output").is_plain_object() {
                    match heard.iter_mut().find(|(p, _)| *p == r.path) {
                        Some((_, said)) => said.push(res.get("output").clone()),
                        None => heard.push((r.path.clone(), vec![res.get("output").clone()])),
                    }
                }
            } else if status == "ok" {
                let out = if res.get("output").is_plain_object() {
                    res.get("output").clone()
                } else {
                    Value::Obj(Obj::new())
                };
                scripts.set(r.path.clone(), out.clone());
                let kept_state = match state.get(&r.path) {
                    Some(kept) if kept.get("stamp").as_str() == Some(run.stamp.as_str()) => {
                        kept.get("state").clone()
                    }
                    _ => Value::Obj(Obj::new()),
                };
                let own = match out.as_obj().and_then(|o| o.get("state")) {
                    Some(s) if s.is_plain_object() => s.clone(),
                    Some(_) => Value::Obj(Obj::new()),
                    None => kept_state,
                };
                state.set(
                    &r.path,
                    crate::obj! {
                        "stamp" => run.stamp.clone(),
                        "state" => own,
                        "last" => out,
                        "lastAt" => o.now,
                    },
                );
            } else if status == "skipped" || first_late(res) {
                // Not run this pass, or late for the first time in a row (one spike of load on
                // the machine): the script's last output, while it is recent and of this script,
                // and no warning. A script late again in a row is warned about below.
                if !run.library
                    && let Some(kept) = state.get(&r.path)
                    && kept.get("stamp").as_str() == Some(run.stamp.as_str())
                    && kept.get("last").truthy()
                {
                    let age = o.now - kept.get("lastAt").to_number();
                    if (0.0..=HOLD_LAST_S).contains(&age) {
                        scripts.set(r.path.clone(), kept.get("last").clone());
                    }
                }
            } else {
                let message = res.get("message");
                let message = if message.truthy() {
                    message.to_js_string()
                } else {
                    String::new()
                };
                let msg = message.replacen(&format!("{}: ", run.file), "", 1);
                let without = if run.library {
                    "the chat plays without it"
                } else {
                    "drawn without it"
                };
                // A timeout turns the script off for a while only (the host's cooldown);
                // anything else until its file or skin changes.
                let why = if status == "timeout" {
                    let retry = res.get("retryMs");
                    let cooldown = if retry.is_finite_num() {
                        format!(" for {}", duration(retry.to_number()))
                    } else {
                        String::new()
                    };
                    let what = if run.library { "the library is " } else { "" };
                    format!("{msg}; {without}{cooldown}, then {what}retried")
                } else if status == "error" {
                    format!("failed: {msg}; {without}")
                } else {
                    format!("{msg}; {without}")
                };
                let key = [file_text, &r.path, "script-failed", &run.reference].join("|");
                // Once the host has turned the script off it only says so; the warning keeps
                // naming why.
                let reason = REASONS.with(|m| {
                    let mut m = m.borrow_mut();
                    if status != "disabled" {
                        m.insert(key.clone(), why.clone());
                    }
                    m.get(&key).cloned().unwrap_or(why)
                });
                let text = if run.library {
                    format!("{}: conversation library {} {reason}", r.id, run.reference)
                } else {
                    format!("{}: script {} {reason}", r.id, run.reference)
                };
                warn(&mut warnings, r, "script-failed", &run.reference, text);
            }
        }
    }
    for &pl in &talkers {
        let r = node(pl);
        let mut out = match scripts.get(&r.path) {
            Some(Value::Obj(o)) => o.clone(),
            _ => Obj::new(),
        };
        let said = heard
            .iter()
            .find(|(p, _)| *p == r.path)
            .map(|(_, s)| s.clone())
            .unwrap_or_default();
        out.set("conversations", Value::Arr(said));
        scripts.set(r.path.clone(), Value::Obj(out));
    }
    Ok(ScriptRun { scripts, warnings })
}
