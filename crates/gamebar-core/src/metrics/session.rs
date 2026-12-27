//! Session values from the statusline payload (`build_values`), and what the session's transcript
//! says (`read_transcript`, `god_flash`).
//!
//! git is not asked here: its values are measured for every session of a worktree ([`super::shared`]).

use serde_json::{Map, Value, json};

use crate::ansi::pyround;
use crate::dirs::{read_json, session_paths};
use crate::host::{FsError, Host, observe};
use crate::json::{num, num_text, parse, stringify, text};

use super::value::{MetricValue, Values, put};

/// Seconds the mugshot stays god after an advisor consult lands.
pub const GOD_FLASH: f64 = 3.0;

/// The most code points a name keeps, so an oversized repo or branch name cannot blow up a box's
/// width; whatever draws the name fits it to its place.
pub const NAME_CLIP: usize = 60;

/// A display label clipped to at most `n` code points, ending with … when cut.
pub fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(n.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// The model id without a `[...]` that ends it (`[1m]`).
fn strip_bracket_suffix(id: &str) -> &str {
    match id.find('[') {
        Some(at) if id.ends_with(']') => &id[..at],
        _ => id,
    }
}

/// A model id as a display name: `claude-opus-5-5[1m]` -> `Opus 5.5`. None when the id has no
/// tier.
fn pretty_model(id: &str) -> Option<String> {
    let id = strip_bracket_suffix(id).replacen("claude-", "", 1);
    // An id may end in the day of its release.
    let id = match id.rsplit_once('-') {
        Some((id, day)) if day.len() == 8 && day.bytes().all(|b| b.is_ascii_digit()) => id,
        _ => &id,
    };
    let mut parts: Vec<&str> = id.split('-').collect();
    // Older ids have the version first: `claude-3-5-sonnet`.
    let is_number = |part: &&&str| part.starts_with(|c: char| c.is_ascii_digit());
    let numbers = parts.iter().take_while(is_number).count();
    parts.rotate_left(numbers);
    let mut letters = parts[0].chars();
    let first = letters.next()?.to_uppercase();
    let name = format!("{first}{} {}", letters.as_str(), parts[1..].join("."));
    Some(name.trim().to_owned())
}

/// What the end of a transcript says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Transcript {
    pub answer: Option<Answer>,
    /// The timestamp of the advisor's last consult.
    pub consulted: Option<String>,
}

/// With what the model gave its last answer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answer {
    pub advisor: Option<String>,
    pub effort: Option<String>,
}

/// How much of a transcript's end is read each time.
const TAIL: usize = 1 << 16;
/// How much more is read while no answer is known, until the last one is in it. Large outputs of tools
/// may lie after it, and a session that goes on has no new answer yet.
const LONGER_TAILS: [usize; 2] = [1 << 20, 1 << 24];

impl Transcript {
    /// What is known with this reading after the one `before`: an end without an answer says
    /// nothing new.
    pub fn after(self, before: &Transcript) -> Transcript {
        Transcript {
            answer: self.answer.or_else(|| before.answer.clone()),
            consulted: self.consulted.or_else(|| before.consulted.clone()),
        }
    }
}

/// The end of the transcript at `p`, a longer one for a `search`, which is
/// made until an answer is known. A recorded render keeps only
/// these values, never the transcript.
pub fn read_transcript<H: Host + ?Sized>(
    host: &mut H,
    p: &str,
    search: bool,
) -> Result<Transcript, String> {
    let read = observe(host, "advisor", |h| {
        let mut found = read_end(h, p, TAIL)?;
        for most in LONGER_TAILS {
            if search && found.answer.is_none() {
                found = read_end(h, p, most)?;
            }
        }
        let has_answer = found.answer.is_some();
        let answer = found.answer.unwrap_or_default();
        Ok(json!([
            answer.advisor,
            found.consulted,
            answer.effort,
            has_answer
        ]))
    })?;
    let field = |i: usize| Some(text(&read[i]).to_owned()).filter(|s| !s.is_empty());
    let answer = Answer {
        advisor: field(0),
        effort: field(2),
    };
    Ok(Transcript {
        answer: (read[3] == true).then_some(answer),
        consulted: field(1),
    })
}

fn read_end<H: Host + ?Sized>(host: &mut H, p: &str, most: usize) -> Result<Transcript, String> {
    let bytes = match host.read_tail(p, most) {
        // A new session has none yet.
        Err(FsError::NotFound) => Vec::new(),
        read => read.map_err(|e| e.to_string())?,
    };
    let chunk = String::from_utf8_lossy(&bytes);
    let mut found = Transcript::default();
    // The newest first.
    for ln in chunk.rsplit('\n') {
        let may_answer = found.answer.is_none() && ln.contains("\"assistant\"");
        let may_consult = found.consulted.is_none() && ln.contains("advisor_tool_result");
        if !may_answer && !may_consult {
            continue;
        }
        let Some(o) = parse(ln) else { continue };
        let message = &o["message"];
        // Claude Code's own messages and those of a subagent say nothing of the session's model.
        let is_answer = o["type"] == "assistant"
            && o["isSidechain"] != true
            && message["model"] != "<synthetic>";
        if may_answer && is_answer {
            found.answer = Some(Answer {
                advisor: o["advisorModel"].as_str().and_then(pretty_model),
                effort: o["effort"].as_str().map(str::to_owned),
            });
        }
        let mut blocks = message["content"].as_array().into_iter().flatten();
        if may_consult && blocks.any(|b| b["type"] == "advisor_tool_result") {
            found.consulted = o["timestamp"].as_str().map(str::to_owned);
        }
    }
    Ok(found)
}

/// Until when the god face shows: a consult seen for the first time starts a flash of `GOD_FLASH`
/// seconds, unless the `first_scan` of the transcript found it, since it is old then. Kept in the
/// session's advisor file.
pub fn god_flash<H: Host + ?Sized>(
    host: &mut H,
    session_id: &str,
    consulted: Option<&str>,
    first_scan: bool,
    now: f64,
) -> f64 {
    let cache = session_paths(host, session_id).adv;
    let mut c = match read_json(host, &cache) {
        Some(Value::Object(o)) => o,
        _ => Map::new(),
    };
    if let Some(at) = consulted
        && c.get("seen").is_none_or(|seen| seen != at)
    {
        if !first_scan || c.contains_key("seen") {
            c.insert("god_until".into(), num(now + GOD_FLASH));
        }
        c.insert("seen".into(), json!(at));
        let _ = host.write(&cache, stringify(&Value::Object(c.clone())).as_bytes());
    }
    c.get("god_until").and_then(Value::as_f64).unwrap_or(0.0)
}

/// The session's values, raw: numbers, plain text, names that may link, lists without icons.
/// Durations are in seconds and the cost in dollars: whatever draws them formats them, so a narrow
/// bar can choose the compact form.
pub fn build_values<H: Host + ?Sized>(host: &H, data: &Value, now: f64) -> Values {
    use MetricValue::{Duration, Money, Percent};
    let mut v = Values::new();
    let context = &data["context_window"];
    let used = |w: &Value| w["used_percentage"].as_f64().map(pyround);
    put(&mut v, "context.used", Percent, used(context));
    let limits = &data["rate_limits"];
    let (five, seven) = (&limits["five_hour"], &limits["seven_day"]);
    put(&mut v, "limits.per5h", Percent, used(five));
    put(&mut v, "limits.per7d", Percent, used(seven));
    let reset = |w: &Value| {
        let at = w["resets_at"].as_f64().filter(|at| *at != 0.0)?;
        Some((at - now).round().max(0.0))
    };
    put(&mut v, "limits.reset5h", Duration, reset(five));
    put(&mut v, "limits.reset7d", Duration, reset(seven));
    let cost = &data["cost"];
    let spent = cost["total_cost_usd"].as_f64().map(|usd| usd.max(0.0));
    put(&mut v, "session.cost", Money, spent);
    let ms = cost["total_duration_ms"].as_f64();
    let secs = ms.map(|ms| (ms / 1000.0).round().max(0.0));
    put(&mut v, "session.duration", Duration, secs);

    let display = text(&data["model"]["display_name"]);
    if !display.is_empty() {
        // The mod knows only the model's id, `claude-opus-5-5`.
        let pretty = Some(display).filter(|d| d.starts_with("claude-"));
        let pretty = pretty.and_then(pretty_model);
        let name = pretty.unwrap_or_else(|| display.split(" (").next().unwrap_or("").to_owned());
        v.insert("model.name", MetricValue::text(&name));
    }
    let effort = text(&data["effort"]["level"]);
    if !effort.is_empty() {
        v.insert("model.effort", MetricValue::Enum(effort.to_owned()));
    }
    if let Some(n) = context["context_window_size"].as_f64().filter(|n| *n > 0.0) {
        let window = if n >= 1_000_000.0 {
            format!("{}M", num_text((n / 1_000_000.0).floor()))
        } else {
            format!("{}K", num_text((n / 1000.0).floor()))
        };
        v.insert("context.size", MetricValue::text(window));
    }
    let style = text(&data["output_style"]["name"]);
    if !style.is_empty() {
        v.insert("model.style", MetricValue::text(style));
    }

    let id = text(&data["session_id"]);
    if !id.is_empty() {
        v.insert("session.id", MetricValue::text(id));
    }

    let cwd = folder(data);
    if !cwd.is_empty() {
        let base = host.paths().basename(cwd.trim_end_matches(['/', '\\']));
        let name = if base.is_empty() { cwd } else { &base };
        v.insert("project.folder", MetricValue::text(clip(name, NAME_CLIP)));
    }
    v
}

/// The session's working directory, "" when the payload names none.
pub fn folder(data: &Value) -> &str {
    match text(&data["cwd"]) {
        "" => text(&data["workspace"]["current_dir"]),
        cwd => cwd,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_clip_by_code_point() {
        assert_eq!(clip("abcdef", 4), "abc…");
        assert_eq!(clip("abcd", 4), "abcd");
        assert_eq!(clip("😀😀😀", 2), "😀…");
    }

    #[test]
    fn a_transcripts_last_answer_and_consult_are_read_from_its_end() {
        use crate::metrics::testhost::MemHost;
        // An answer, then more than 64 KiB of other lines (cut inside a two-byte character).
        let transcript = |tail: &str| {
            let first = r#"{"type":"assistant","advisorModel":"claude-haiku-4-5","effort":"low"}"#;
            let mut lines = vec![first.to_string()];
            for i in 0..70 {
                let pad = format!("{}{i}", "é".repeat(499));
                lines.push(stringify(&json!({ "type": "x", "pad": pad })));
            }
            lines.join("\n") + "\n" + tail
        };
        let tail = [
            r#"{"type":"assistant","advisorModel":"claude-opus-5-5[1m]","effort":"max"}"#,
            "not json \"assistant\" {",
            "{\"type\":\"assistant\",\"advisorModel\":\"claude-sonnet-5-5\",\"effort\":\"high\",\"message\":{\"content\":[{\"type\":\"advisor_tool_result\"}]},\"timestamp\":\"2026-11-01T10:05:00.000Z\"}\r",
            r#"{"type":"assistant","isSidechain":true,"effort":"low"}"#,
            r#"{"type":"assistant","message":{"model":"<synthetic>"}}"#,
            r#"{"type":"user","message":{"content":"\"assistant\""}}"#,
            r#"{"message":{"content":[{"type":"text"},{"type":"advisor_tool_result"}]},"timestamp":"2026-11-01T10:06:00.000Z"}"#,
            "",
        ]
        .join("\n");
        let mut h = MemHost::new();
        h.put("/t/a.jsonl", &transcript(&tail));
        h.put("/t/b.jsonl", &transcript(""));
        let off = r#"{"type":"assistant","effort":"high"}"#;
        h.put("/t/c.jsonl", &(transcript(&tail) + off));
        assert!(h.text("/t/b.jsonl").unwrap().len() > TAIL);
        let answer = |advisor: Option<&str>, effort: &str| {
            Some(Answer {
                advisor: advisor.map(str::to_owned),
                effort: Some(effort.to_owned()),
            })
        };
        let mut read = |p: &str, first| read_transcript(&mut h, p, first).unwrap();
        let a = read("/t/a.jsonl", false);
        assert_eq!(a.answer, answer(Some("Sonnet 5.5"), "high"));
        assert_eq!(a.consulted.as_deref(), Some("2026-11-01T10:06:00.000Z"));
        // Without an advisor the last answer has none.
        assert_eq!(read("/t/c.jsonl", false).answer, answer(None, "high"));
        // An answer that lies further back is looked for once, and kept from then on.
        let early = read("/t/b.jsonl", true);
        assert_eq!(early.answer, answer(Some("Haiku 4.5"), "low"));
        let later = read("/t/b.jsonl", false);
        assert_eq!(later, Transcript::default());
        assert_eq!(later.after(&early), early);
        assert_eq!(a.clone().after(&early), a);
        for missing in ["/t/missing.jsonl", ""] {
            assert_eq!(read(missing, true), Transcript::default());
        }
    }

    #[test]
    fn model_ids_read_as_display_names() {
        assert_eq!(pretty_model("claude-opus-5-5[1m]").unwrap(), "Opus 5.5");
        assert_eq!(pretty_model("claude-fable-5-2").unwrap(), "Fable 5.2");
        assert_eq!(
            pretty_model("claude-haiku-4-5-20251001").unwrap(),
            "Haiku 4.5"
        );
        assert_eq!(
            pretty_model("claude-3-5-sonnet-20241022").unwrap(),
            "Sonnet 3.5"
        );
        assert_eq!(pretty_model("sonnet").unwrap(), "Sonnet");
        assert_eq!(pretty_model("x[a][b]").unwrap(), "X");
        assert_eq!(pretty_model("-opus"), None);
    }

    #[test]
    fn the_models_name_is_for_people_whether_it_came_as_an_id_or_not() {
        use crate::metrics::testhost::MemHost;
        for (given, want) in [
            ("claude-opus-5-6", "Opus 5.6"),
            ("claude-opus-5-6[1m]", "Opus 5.6"),
            ("Opus 5.6 (1M context)", "Opus 5.6"),
            ("my-own-model", "my-own-model"),
        ] {
            let data = json!({ "model": { "display_name": given } });
            let v = build_values(&MemHost::new(), &data, 0.0);
            assert_eq!(v["model.name"].as_text(), Some(want), "{given}");
        }
    }
}
