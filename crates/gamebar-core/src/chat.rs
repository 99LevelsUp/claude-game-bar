//! The platform's conversation library: questions and answers about the session's metrics. Every
//! chat plays it; a skin's own libraries replace, drop or add to its conversations by key.
//!
//! A conversation library is a function of the session's facts that returns the conversations that
//! apply right now, and the cast that speaks them:
//!   { cast: { <role>: <name> }, conversations: { <key>: [<line>, ...] } }
//!
//! A line is one of:
//!   [role, text]               a message, drawn "<name> text"; role "me" is the running model, any
//!                              other role is a name from the cast (or the role itself when the
//!                              cast does not name it)
//!   [role, [text, backup...]]  the first text whose {placeholders} are all known
//!   "text"                     a plain line, drawn in the chat's system colour
//!   [{ text, role }, ...]      parts in their own colours: role "text", "me", "system" or "accent"
//! Text may name any fact below and any cast role in braces ({ctx}, {me}, {a}); a line with a fact
//! that is not known is left out.
//!
//! The keys of this library, which a skin drops or replaces by name. A key ending in .ask is a
//! question, .answer its reply; the others are said without being asked:
//!   session.ask session.answer   what the session works on      branch.ask branch.answer
//!   changes.answer               changed files                  effort.ask effort.answer
//!   fast.ask fast.answer         permission.answer              style.ask style.answer
//!   advisor.answer               ctx.ask ctx.answer ctx.low     lines.answer
//!   cost.ask cost.answer         limit5h.ask limit5h.answer     limit7d.answer
//!   headroom.answer              agents.answer agent.answer     tasks.answer
//!   task.ask task.answer         next.ask next.answer           done.answer
//!   errors.ask errors.answer     push.ask push.ahead push.behind push.synced
//!   pr.answer                    cpu.ask cpu.answer             ram.answer disk.full
//!   processes.answer             busy.answer                    saved.answer lingua.answer
//!   uptime.answer                clock.answer

use crate::js::{Obj, Value, js_trim, math_round};
use crate::metrics::format::format_value;
use crate::metrics::models::SEED_FAMILY;

/// `textOf(v)`: the trimmed text of a value (an object's `text`), or None when it is empty.
fn text_of(v: &Value) -> Option<String> {
    let v = match v {
        Value::Obj(o) => o.at("text"),
        other => other,
    };
    if v.is_nullish() {
        return None;
    }
    let s = js_trim(&v.to_js_string()).to_string();
    if s.is_empty() { None } else { Some(s) }
}

fn num_of(v: &Value) -> Option<f64> {
    v.as_num().filter(|n| n.is_finite())
}

/// A raw value of a formatted type as the bar shows it, or None.
fn shown(ty: &str, v: &Value) -> Option<String> {
    if v.is_nullish() {
        return None;
    }
    text_of(&Value::Str(format_value(ty, v, false)))
}

fn pct_of(v: &Value) -> Option<f64> {
    num_of(v).map(math_round)
}

fn list_of(v: &Value) -> &[Value] {
    v.as_arr().map(Vec::as_slice).unwrap_or(&[])
}

fn flag(pairs: &Value, name: &str) -> Option<String> {
    list_of(pairs)
        .iter()
        .find(|p| matches!(p, Value::Arr(a) if a.first().and_then(Value::as_str) == Some(name)))
        .and_then(|hit| text_of(hit.idx(1)))
}

fn opt_num(v: Option<f64>) -> Value {
    v.map(Value::Num).unwrap_or(Value::Null)
}

/// The model family: the value the bar learned, else the seed the learning starts from.
fn family_of(v: &Value) -> Value {
    let list: Vec<Value> = list_of(v)
        .iter()
        .filter(|n| n.as_str().is_some_and(|s| !js_trim(s).is_empty()))
        .cloned()
        .collect();
    if list.is_empty() {
        Value::Arr(SEED_FAMILY.iter().map(|s| Value::str(*s)).collect())
    } else {
        Value::Arr(list)
    }
}

/// Every fact the chat can say, from the session's raw metric values: strings and numbers, null
/// when unknown, and `family`, the model family as a list. They travel as JSON to a script
/// library.
pub fn facts(values: &Obj) -> Obj {
    let v = |k: &str| values.at(k);
    let mut f = Obj::new();
    f.set("family", family_of(v("model.family")));
    f.set("model", Value::from(text_of(v("model.name"))));
    f.set("effort", Value::from(text_of(v("model.effort"))));
    f.set("window", Value::from(text_of(v("model.window"))));
    f.set("thinking", Value::from(flag(v("model.mode"), "thinking")));
    f.set("fast", Value::from(flag(v("model.mode"), "fast")));
    let permission = text_of(v("model.permission"));
    // Claude Code's permission modes, by the word the chat says.
    let said = match permission.as_deref() {
        Some("plan") => Some("plan".to_string()),
        Some("auto") | Some("acceptEdits") => Some("auto".to_string()),
        Some("bypassPermissions") => Some("bypass".to_string()),
        _ => permission,
    };
    f.set("permission", Value::from(said));
    f.set("style", Value::from(text_of(v("model.style"))));
    f.set("advisor", Value::from(text_of(v("advisor.model"))));

    let ctx = pct_of(v("context.hp"));
    f.set("ctx", opt_num(ctx));
    f.set("ctxLeft", opt_num(ctx.map(|c| 100.0 - c)));
    let p5 = pct_of(v("ratelimit.5h"));
    f.set("p5", opt_num(p5));
    f.set("p5Left", opt_num(p5.map(|c| 100.0 - c)));
    f.set(
        "reset5h",
        Value::from(shown("duration", v("usage.reset5h"))),
    );
    f.set("p7", opt_num(pct_of(v("ratelimit.7d"))));
    f.set(
        "reset7d",
        Value::from(shown("duration", v("usage.reset7d"))),
    );
    f.set("headroom", opt_num(pct_of(v("health.headroom"))));
    f.set("cost", Value::from(shown("money", v("cost.total"))));

    f.set("session", Value::from(text_of(v("session.title"))));
    f.set("project", Value::from(text_of(v("loc.cwd"))));
    f.set("branch", Value::from(text_of(v("git.branch"))));
    f.set("changed", opt_num(num_of(v("git.status"))));
    f.set("behind", opt_num(num_of(v("git.behind"))));
    f.set("ahead", opt_num(num_of(v("git.ahead"))));
    f.set("added", opt_num(num_of(v("loc.added"))));
    f.set("removed", opt_num(num_of(v("loc.removed"))));
    f.set("pr", Value::from(text_of(v("pr.state"))));

    let geiger: Vec<f64> = list_of(v("act.geiger")).iter().filter_map(num_of).collect();
    f.set(
        "busy",
        if geiger.is_empty() {
            Value::Null
        } else {
            let sum = geiger.iter().fold(0.0, |a, x| a + x);
            Value::Num(math_round((sum / geiger.len() as f64) * 100.0))
        },
    );
    f.set("agents", opt_num(num_of(v("act.agents"))));
    let squad: Vec<&Value> = list_of(v("act.subagents"))
        .iter()
        .filter(|x| matches!(x, Value::Arr(_)))
        .collect();
    f.set(
        "agent",
        Value::from(squad.first().and_then(|s| text_of(s.idx(0)))),
    );
    f.set(
        "agentTime",
        Value::from(squad.first().and_then(|s| text_of(s.idx(1)))),
    );
    f.set("tasks", Value::from(shown("ratio", v("act.tasks"))));
    let tasks: Vec<&Value> = list_of(v("act.tasklist"))
        .iter()
        .filter(|t| t.truthy() && t.type_of() == "object")
        .collect();
    let with_status = |s: &str| tasks.iter().find(|t| t.get("status").as_str() == Some(s));
    f.set(
        "task",
        Value::from(with_status("in_progress").and_then(|t| text_of(t.get("text")))),
    );
    f.set(
        "nextTask",
        Value::from(with_status("pending").and_then(|t| text_of(t.get("text")))),
    );
    let done = tasks
        .iter()
        .rfind(|t| t.get("status").as_str() == Some("completed"));
    f.set(
        "doneTask",
        Value::from(done.and_then(|t| text_of(t.get("text")))),
    );
    f.set("errors", opt_num(num_of(v("act.errors"))));

    // The tokens saved and, when known, the share they were of the original: "8.3k 63%".
    let saving = |count: &Value, share: &Value| -> Value {
        match shown("count", count) {
            None => Value::Null,
            Some(c) => match num_of(share) {
                None => Value::Str(c),
                Some(s) => Value::Str(format!("{c} {}%", crate::js::num_to_string(math_round(s)))),
            },
        }
    };
    f.set("saved", saving(v("save.leanctx"), v("save.leanctx.share")));
    f.set("lingua", saving(v("save.lingua"), v("save.lingua.share")));

    f.set("cpu", opt_num(pct_of(v("sys.cpu"))));
    let cores: Vec<f64> = list_of(v("sys.cores")).iter().filter_map(num_of).collect();
    f.set(
        "cores",
        if cores.is_empty() {
            Value::Null
        } else {
            Value::Num(cores.len() as f64)
        },
    );
    f.set(
        "hotCore",
        if cores.is_empty() {
            Value::Null
        } else {
            Value::Num(math_round(
                crate::nodes::jmax_all(cores.iter().copied()) * 100.0,
            ))
        },
    );
    f.set("ram", opt_num(pct_of(v("sys.ram"))));
    f.set("disk", opt_num(pct_of(v("sys.disk"))));
    f.set("processes", opt_num(num_of(v("sys.zombies"))));
    f.set("uptime", Value::from(shown("duration", v("sys.session"))));
    f.set("clock", Value::from(shown("time", v("sys.clock"))));
    // The clock is the local time of day in seconds since midnight.
    f.set(
        "hour",
        match num_of(v("sys.clock")) {
            None => Value::Null,
            Some(c) => Value::Num(((((c % 86400.0) + 86400.0) % 86400.0) / 3600.0).floor()),
        },
    );
    f
}

/// `x > 0` for a fact that may be null.
fn gt0(v: &Value) -> bool {
    v.to_number() > 0.0
}

fn known(v: &Value) -> bool {
    !v.is_nullish()
}

fn msg(role: &str, said: Value) -> Value {
    Value::Arr(vec![Value::str(role), said])
}

fn alts(texts: &[&str]) -> Value {
    Value::Arr(texts.iter().map(|t| Value::str(*t)).collect())
}

/// The conversations that apply to the facts `f`, in the order they play: `{ cast, conversations
/// }`.
pub fn conversations(f: &Obj) -> Value {
    let g = |k: &str| f.at(k);
    let mut c = Obj::new();
    say_all(&mut c, g);
    crate::obj! {
        "cast" => crate::obj! { "a" => "Ada", "b" => "Ben" },
        "conversations" => Value::Obj(c),
    }
}

fn say_all<'a>(c: &mut Obj, g: impl Fn(&str) -> &'a Value) {
    let mut say = |key: &str, when: bool, line: Value| {
        if when {
            c.set(key, Value::Arr(vec![line]));
        }
    };
    let session = g("session").truthy() || g("project").truthy();
    say(
        "session.ask",
        session,
        msg("a", Value::str("hey {me}, what are you working on?")),
    );
    say(
        "session.answer",
        session,
        msg(
            "me",
            alts(&["{session}, in {project}", "{session}", "{project}"]),
        ),
    );
    say(
        "branch.ask",
        g("branch").truthy(),
        msg("a", Value::str("which branch?")),
    );
    say(
        "branch.answer",
        g("branch").truthy(),
        msg("me", Value::str("{branch}")),
    );
    say(
        "changes.answer",
        known(g("changed")),
        msg(
            "me",
            Value::str(if gt0(g("changed")) {
                "{changed} files changed so far"
            } else {
                "no changes yet. just looking around"
            }),
        ),
    );

    say(
        "effort.ask",
        g("effort").truthy(),
        msg("b", Value::str("{me}, what's your effort level?")),
    );
    say(
        "effort.answer",
        g("effort").truthy(),
        msg(
            "me",
            alts(&["{effort}. thinking is {thinking}", "{effort}"]),
        ),
    );
    say(
        "fast.ask",
        g("fast").truthy(),
        msg("b", Value::str("fast mode?")),
    );
    say(
        "fast.answer",
        g("fast").truthy(),
        msg("me", Value::str("fast mode {fast}")),
    );
    let permission = match g("permission").as_str() {
        Some("plan") => Some("plan mode. just looking, not touching"),
        Some("auto") => Some("auto mode. no questions asked"),
        Some("bypass") => Some("bypass mode. no permission checks"),
        _ => None,
    };
    if let Some(text) = permission {
        say("permission.answer", true, msg("me", Value::str(text)));
    }
    let style = g("style").truthy() && g("style").as_str() != Some("default");
    say(
        "style.ask",
        style,
        msg("b", Value::str("what output style?")),
    );
    say("style.answer", style, msg("me", Value::str("{style}")));
    say(
        "advisor.answer",
        g("advisor").truthy(),
        msg("me", Value::str("my advisor is {advisor}")),
    );

    say(
        "ctx.ask",
        known(g("ctx")),
        msg("b", Value::str("how full is your context?")),
    );
    say(
        "ctx.answer",
        known(g("ctx")),
        msg(
            "me",
            alts(&[
                "context {ctx}% full, out of {window}",
                "context {ctx}% full",
            ]),
        ),
    );
    say(
        "ctx.low",
        known(g("ctxLeft")) && g("ctxLeft").to_number() <= 25.0,
        msg(
            "a",
            Value::str("{me}, only {ctxLeft}% of your context is left"),
        ),
    );
    say(
        "lines.answer",
        known(g("added")),
        msg(
            "me",
            alts(&[
                "{added} lines added, {removed} removed",
                "{added} lines added",
            ]),
        ),
    );
    say(
        "cost.ask",
        g("cost").truthy(),
        msg("a", Value::str("how much has it cost?")),
    );
    say(
        "cost.answer",
        g("cost").truthy(),
        msg("me", Value::str("{cost} so far")),
    );
    say(
        "limit5h.ask",
        known(g("p5")),
        msg("b", Value::str("{me}, how close are you to your limits?")),
    );
    say(
        "limit5h.answer",
        known(g("p5")),
        msg(
            "me",
            alts(&[
                "5h limit at {p5}%, resets in {reset5h}",
                "5h limit at {p5}%",
            ]),
        ),
    );
    say(
        "limit7d.answer",
        known(g("p7")),
        msg(
            "me",
            alts(&[
                "and the week is at {p7}%, resets in {reset7d}",
                "and the week is at {p7}%",
            ]),
        ),
    );
    say(
        "headroom.answer",
        known(g("headroom")),
        msg("me", Value::str("{headroom}% of my usage headroom left")),
    );

    say(
        "agents.answer",
        true,
        msg(
            "me",
            Value::str(if gt0(g("agents")) {
                "{agents} subagents working for me"
            } else {
                "working alone today"
            }),
        ),
    );
    say(
        "agent.answer",
        g("agent").truthy(),
        msg(
            "me",
            alts(&[
                "one is doing: {agent} ({agentTime})",
                "one is doing: {agent}",
            ]),
        ),
    );
    say(
        "tasks.answer",
        true,
        msg("me", alts(&["tasks: {tasks}", "no task list yet"])),
    );
    say(
        "task.ask",
        true,
        msg("a", Value::str("what are you doing now?")),
    );
    say(
        "task.answer",
        true,
        msg("me", alts(&["{task}", "just thinking"])),
    );
    say(
        "next.ask",
        g("nextTask").truthy(),
        msg("a", Value::str("and after that?")),
    );
    say(
        "next.answer",
        g("nextTask").truthy(),
        msg("me", Value::str("{nextTask}")),
    );
    say(
        "done.answer",
        g("doneTask").truthy(),
        msg("me", Value::str("just finished: {doneTask}")),
    );
    say(
        "errors.ask",
        known(g("errors")),
        msg("b", Value::str("any errors?")),
    );
    say(
        "errors.answer",
        known(g("errors")),
        msg(
            "me",
            Value::str(if gt0(g("errors")) {
                "{errors} failed tool calls so far"
            } else {
                "no failed tool calls"
            }),
        ),
    );

    say(
        "push.ask",
        known(g("ahead")),
        msg("a", Value::str("did you push yet?")),
    );
    say(
        "push.ahead",
        gt0(g("ahead")),
        msg("me", Value::str("{ahead} commits to push")),
    );
    say(
        "push.behind",
        gt0(g("behind")),
        msg("me", Value::str("{behind} new commits to pull first")),
    );
    say(
        "push.synced",
        known(g("ahead")) && g("ahead").as_num() == Some(0.0) && !gt0(g("behind")),
        msg("me", Value::str("all synced")),
    );
    say(
        "pr.answer",
        g("pr").truthy(),
        msg("me", Value::str("pull request {pr} is open")),
    );

    say(
        "cpu.ask",
        known(g("cpu")),
        msg("b", Value::str("{me}, how's the CPU?")),
    );
    say(
        "cpu.answer",
        known(g("cpu")),
        msg(
            "me",
            alts(&["{cpu}% on {cores} cores. one is at {hotCore}%", "{cpu}%"]),
        ),
    );
    say(
        "ram.answer",
        known(g("ram")),
        msg("me", alts(&["RAM {ram}%, disk {disk}%", "RAM {ram}%"])),
    );
    say(
        "disk.full",
        known(g("disk")) && g("disk").to_number() >= 90.0,
        msg("b", Value::str("your disk is almost full")),
    );
    say(
        "processes.answer",
        gt0(g("processes")),
        msg("me", Value::str("{processes} bash processes still running")),
    );
    say(
        "busy.answer",
        known(g("busy")),
        msg("me", Value::str("i've been busy {busy}% of the last 30s")),
    );
    say(
        "saved.answer",
        g("saved").truthy(),
        msg("me", Value::str("lean-ctx saved me {saved} tokens")),
    );
    say(
        "lingua.answer",
        g("lingua").truthy(),
        msg("me", Value::str("llmlingua saved {lingua} more")),
    );
    say(
        "uptime.answer",
        g("uptime").truthy(),
        msg("me", Value::str("we've been at it for {uptime}")),
    );
    say(
        "clock.answer",
        g("clock").truthy(),
        msg("b", Value::str("it's {clock}")),
    );
}
