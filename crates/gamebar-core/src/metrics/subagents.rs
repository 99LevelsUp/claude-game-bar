//! What Claude Code itself says about a running subagent.
//!
//! The hooks tell the bar only a subagent's id and type. Its description is in the Agent launch,
//! but parallel launches of one type start in any order and a launch without a type names none, so
//! matching the two by order mixes the labels up. Claude Code keeps a small file per subagent next
//! to the session's transcript, `<transcript>/subagents/agent-<id>.meta.json`, with the launch's
//! `description` and `finished` once the subagent is done. The bar reads that file for the label,
//! and leaves out a subagent that is finished even when its SubagentStop never arrived. A file that
//! is not there means "nothing known": the bar falls back to what the hooks told it.
//!
//! (3.x kept each file's result in memory until the file changed; the result is the same, so the
//! port reads it each time.)

use crate::host::{Host, observe};
use crate::js::{Obj, Value, js_trim, json_parse};

/// `^[A-Za-z0-9_-]{1,64}$`
fn plain_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// The record file of subagent `id` of the session whose transcript is `transcript`, or None.
pub fn meta_file<H: Host + ?Sized>(host: &H, transcript: &Value, id: &str) -> Option<String> {
    let t = transcript.as_str()?;
    if !t.ends_with(".jsonl") || !plain_id(id) {
        return None;
    }
    let paths = host.paths();
    let base = paths.basename(t);
    // path.basename(t, ".jsonl"): the extension is cut unless it is the whole name.
    let stem = if base != ".jsonl" {
        base.strip_suffix(".jsonl").unwrap_or(&base).to_string()
    } else {
        base.clone()
    };
    let dir = paths.join(&[&paths.dirname(t), &stem, "subagents"]);
    Some(paths.join(&[&dir, &format!("agent-{id}.meta.json")]))
}

/// `{ description, finished }` of subagent `id`, or null when Claude Code has no file for it. A
/// recorded render keeps only these.
pub fn subagent_meta<H: Host + ?Sized>(
    host: &mut H,
    transcript: &Value,
    id: &str,
) -> Result<Value, String> {
    observe(host, "subagent", |h| Ok(read_meta(h, transcript, id)))
}

fn read_meta<H: Host + ?Sized>(host: &mut H, transcript: &Value, id: &str) -> Value {
    let Some(file) = meta_file(host, transcript, id) else {
        return Value::Null;
    };
    if host.stat(&file).is_err() {
        return Value::Null;
    }
    // A half-written file: the next render reads it again.
    let Ok(m) = host
        .read_text(&file)
        .map_err(|_| ())
        .and_then(|t| json_parse(&t).map_err(|_| ()))
    else {
        return Value::Null;
    };
    if m.is_nullish() {
        return Value::Null; // reading a property of null threw in 3.x
    }
    let description = match m.get("description").as_str() {
        Some(d) if !js_trim(d).is_empty() => Value::str(js_trim(d)),
        _ => Value::Null,
    };
    let mut o = Obj::new();
    o.set("description", description);
    o.set(
        "finished",
        Value::Bool(matches!(m.get("finished"), Value::Bool(true))),
    );
    Value::Obj(o)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::js::json_stringify;
    use crate::metrics::activity::activity_values;
    use crate::metrics::journal::fold_batch;
    use crate::metrics::testhost::MemHost;
    use crate::obj;

    const TRANSCRIPT: &str = "/sb/project/sess-1.jsonl";
    const DIR: &str = "/sb/project/sess-1/subagents";

    fn line(name: &str, ev: Value, ts: f64) -> String {
        json_stringify(&obj! { "name" => name, "ev" => ev, "ts" => ts }, "").unwrap()
    }
    fn launch(desc: &str, kind: Option<&str>, ts: f64) -> String {
        let mut input = Obj::new();
        input.set("description", Value::str(desc));
        if let Some(k) = kind {
            input.set("subagent_type", Value::str(k));
        }
        line(
            "PreToolUse",
            obj! { "tool_name" => "Agent", "tool_input" => Value::Obj(input) },
            ts,
        )
    }
    fn start(id: &str, ts: f64) -> String {
        let ev = obj! { "agent_id" => id, "agent_type" => "general-purpose" };
        line("SubagentStart", ev, ts)
    }
    fn stop(id: &str, ts: f64) -> String {
        let ev = obj! { "agent_id" => id, "agent_type" => "general-purpose" };
        line("SubagentStop", ev, ts)
    }
    fn meta(h: &mut MemHost, id: &str, description: &str, finished: bool) {
        let m = obj! {
            "agentType" => "general-purpose",
            "description" => description,
            "toolUseId" => format!("toolu_{id}"),
            "finished" => finished,
        };
        h.put(
            &format!("{DIR}/agent-{id}.meta.json"),
            &json_stringify(&m, "").unwrap(),
        );
    }
    fn fold(h: &mut MemHost, st: &mut Obj, lines: &[String]) {
        fold_batch(h, st, lines.iter().map(String::as_str)).unwrap();
    }
    fn labels(v: &Obj) -> Vec<String> {
        v.at("act.subagents")
            .as_arr()
            .unwrap()
            .iter()
            .map(|a| a.idx(0).to_js_string())
            .collect()
    }
    fn with_meta(h: &mut MemHost, st: &Obj, now: f64) -> Obj {
        let st = Value::Obj(st.clone());
        let t = Value::str(TRANSCRIPT);
        activity_values(&st, now, |id| subagent_meta(h, &t, id)).unwrap()
    }
    fn without_meta(st: &Obj, now: f64) -> Obj {
        activity_values(&Value::Obj(st.clone()), now, |_| Ok(Value::Null)).unwrap()
    }

    #[test]
    fn claude_codes_record_of_a_subagent() {
        let mut h = MemHost::new();
        h.put(TRANSCRIPT, "");
        let t = Value::str(TRANSCRIPT);
        assert_eq!(
            meta_file(&h, &t, "a1b2").as_deref(),
            Some("/sb/project/sess-1/subagents/agent-a1b2.meta.json")
        );
        assert!(meta_file(&h, &t, "../x").is_none());
        assert!(meta_file(&h, &t, "").is_none());
        assert!(meta_file(&h, &Value::str("t.txt"), "a1").is_none());
        assert!(meta_file(&h, &Value::Null, "a1").is_none());
        assert!(matches!(
            subagent_meta(&mut h, &t, "nope").unwrap(),
            Value::Null
        ));
        meta(&mut h, "a1", "Simplify review: test value", false);
        assert_eq!(
            json_stringify(&subagent_meta(&mut h, &t, "a1").unwrap(), "").unwrap(),
            r#"{"description":"Simplify review: test value","finished":false}"#
        );
        meta(&mut h, "a1", "Simplify review: test value", true);
        assert!(
            subagent_meta(&mut h, &t, "a1")
                .unwrap()
                .get("finished")
                .truthy()
        );
    }

    #[test]
    fn labels_come_from_the_record() {
        let mut h = MemHost::new();
        // Two parallel launches of one type, started in the other order.
        let mut st = Obj::new();
        let lines = [
            launch(
                "Simplify review: test value",
                Some("general-purpose"),
                100.0,
            ),
            launch("Simplify review: comments", Some("general-purpose"), 101.0),
            start("b2", 102.0),
            start("b1", 102.0001),
        ];
        fold(&mut h, &mut st, &lines);
        meta(&mut h, "b1", "Simplify review: test value", false);
        meta(&mut h, "b2", "Simplify review: comments", false);
        let v = with_meta(&mut h, &st, 110.0);
        let got = labels(&v);
        assert_eq!(v.at("act.agents").as_num(), Some(2.0));
        assert!(got.contains(&"Simplify review: test value".to_string()));
        assert!(got.contains(&"Simplify review: comments".to_string()));
        assert_ne!(got[0], got[1]);

        // Without a record the launches matched by type still label them.
        let v = without_meta(&st, 110.0);
        assert_eq!(v.at("act.agents").as_num(), Some(2.0));
        assert!(labels(&v).iter().all(|l| l.starts_with("Simplify review")));

        // A launch that names no type matches a general-purpose start.
        let mut untyped = Obj::new();
        let lines = [
            launch("Adversarial review", None, 200.0),
            start("c1", 201.0),
        ];
        fold(&mut h, &mut untyped, &lines);
        assert_eq!(
            labels(&without_meta(&untyped, 205.0))[0],
            "Adversarial review"
        );
    }

    #[test]
    fn a_subagent_counts_while_it_runs() {
        let mut h = MemHost::new();
        let mut long = Obj::new();
        let lines = [
            launch("Long review", Some("general-purpose"), 1000.0),
            start("d1", 1001.0),
        ];
        fold(&mut h, &mut long, &lines);
        fold(
            &mut h,
            &mut long,
            &[line("PreToolUse", obj! { "tool_name" => "Read" }, 1531.0)],
        );
        assert_eq!(
            without_meta(&long, 1531.0).at("act.agents").as_num(),
            Some(1.0)
        );
        fold(&mut h, &mut long, &[stop("d1", 1600.0)]);
        assert_eq!(
            without_meta(&long, 1600.0).at("act.agents").as_num(),
            Some(0.0)
        );
        // One Claude Code marks finished is gone without its SubagentStop.
        let mut lost = Obj::new();
        let lines = [
            launch("Lost stop", Some("general-purpose"), 2000.0),
            start("e1", 2001.0),
        ];
        fold(&mut h, &mut lost, &lines);
        meta(&mut h, "e1", "Lost stop", true);
        assert_eq!(
            with_meta(&mut h, &lost, 2100.0).at("act.agents").as_num(),
            Some(0.0)
        );
    }
}
