//! The `chat` visual: a chat log that plays conversations, newest line at the bottom, one message
//! every few seconds, picked by the clock. It costs no tokens; the conversations are written ahead
//! and chosen by what the session's metrics say.
//!
//! Where the conversations come from, in this order:
//!   1. the platform's metrics library (`crate::chat`), which always plays;
//!   2. the conversation libraries the skin names in `libraries`, which the script pass runs and
//!      hands to the draw as `script.conversations`, and which are silent where no scripts run;
//!   3. the skin's own `conversations`.
//!
//! A later source replaces a conversation of an earlier one with the same key, in its place; a new
//! key plays after the rest. Then every key in `drop` is left out.
//!
//! A skin's own conversation is text, one line per line: "role: text" is a message ("me" is the
//! running model, another role a name of the cast or the name itself), any other line a plain line
//! in the system colour. Facts and cast roles in braces are filled in, as in a library's lines.

use indexmap::IndexMap;

use super::Leaf;
use crate::chat::{conversations as metrics_library, facts as metric_facts};
use crate::js::{Obj, Value, js_trim};
use crate::nodes::Size;
use crate::nodes::paint::{Rgb, bg_esc, blank, fg_esc, paint_rgb, rgb_of};
use crate::nodes::schema::{Schema, param};
use crate::text::vlen;

// Timing feels like people typing: an answer to a question comes quickly, anything else after a
// varied pause. The pauses are fixed per line (not truly random), so every render in the same
// second shows the same chat.
const ANSWER_DELAY_S: f64 = 2.0;
const PAUSE_MIN_S: u32 = 3;
const PAUSE_MAX_S: u32 = 10;
const STRIP: Rgb = [26.0, 26.0, 26.0];

fn map(pairs: &[(&str, &str)]) -> Value {
    let mut o = Obj::new();
    for (k, v) in pairs {
        o.set(*k, Value::str(*v));
    }
    Value::Obj(o)
}

pub fn params() -> Schema {
    let list = |xs: &[&str]| Value::Arr(xs.iter().map(|x| Value::str(*x)).collect());
    vec![
        (
            "libraries",
            param(
                "list",
                Value::Arr(vec![]),
                "Conversation libraries played after the metrics library: game assets (<game>:<path>); they run in the render daemon only",
            ),
        ),
        (
            "drop",
            param(
                "list",
                Value::Arr(vec![]),
                "Keys of conversations that never play",
            ),
        ),
        (
            "conversations",
            param(
                "map",
                Value::Obj(Obj::new()),
                "The skin's own conversations by key, one \"role: text\" line per line",
            ),
        ),
        (
            "system_color",
            param("color", Value::str("#ffff55"), "Colour of plain lines"),
        ),
        (
            "accent_color",
            param(
                "color",
                Value::str("#55ff55"),
                "Colour of the parts of a line a library marks as accent",
            ),
        ),
        (
            "effort_colors",
            param(
                "map",
                map(&[
                    ("low", "#ff5555"),
                    ("medium", "#ffaa00"),
                    ("high", "#55ff55"),
                    ("xhigh", "#55ffff"),
                    ("max", "rainbow"),
                ]),
                "Colour (#rrggbb, or rainbow) of the running model's name at each effort level",
            ),
        ),
        (
            "rainbow",
            param(
                "list",
                list(&[
                    "#ff5555", "#ffaa00", "#ffff55", "#55ff55", "#55ffff", "#5555ff", "#ff55ff",
                ]),
                "The colours a rainbow name cycles through",
            ),
        ),
    ]
}

pub fn size() -> Size {
    Size::new(18.0, 40.0, f64::INFINITY, 6.0, 1.0)
}

/// One styled part of a message.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub text: String,
    pub role: String,
}

fn part(text: impl Into<String>, role: &str) -> Part {
    Part {
        text: text.into(),
        role: role.into(),
    }
}

/// Fill {placeholders} from the cast and the facts; None when one is not known.
fn fill(t: &Value, cast: &Obj, f: &Obj) -> Option<String> {
    let s = t.as_str()?;
    let mut out = String::new();
    let mut missing = false;
    let mut rest = s;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        let name_len = after
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
            .count();
        if name_len > 0 && after.as_bytes().get(name_len) == Some(&b'}') {
            out.push_str(&rest[..open]);
            let k = &after[..name_len];
            if let Some(name) = cast.get(k) {
                out.push_str(&name.to_js_string());
            } else {
                let v = f.get(k).cloned().unwrap_or(Value::Null);
                if v.is_nullish() || v.as_str() == Some("") {
                    missing = true;
                } else {
                    out.push_str(&v.to_js_string());
                }
            }
            rest = &after[name_len + 1..];
        } else {
            out.push_str(&rest[..open + 1]);
            rest = after;
        }
    }
    out.push_str(rest);
    if missing { None } else { Some(out) }
}

const ROLES: [&str; 4] = ["text", "me", "system", "accent"];

/// One line of a conversation as styled parts, or None to leave it out.
fn message(line: &Value, cast: &Obj, f: &Obj) -> Option<Vec<Part>> {
    if let Value::Str(_) = line {
        return fill(line, cast, f).map(|t| vec![part(t, "system")]);
    }
    let Value::Arr(a) = line else { return None };
    if a.is_empty() {
        return None;
    }
    if a[0].is_plain_object() {
        let mut parts = Vec::new();
        for p in a {
            let Value::Obj(o) = p else { return None };
            let role = o
                .at("role")
                .as_str()
                .filter(|r| ROLES.contains(r))
                .unwrap_or("text");
            parts.push(part(fill(o.at("text"), cast, f)?, role));
        }
        return Some(parts);
    }
    let role = a[0].as_str()?;
    let said = a.get(1).cloned().unwrap_or_default();
    let options = match said {
        Value::Arr(o) => o,
        other => vec![other],
    };
    let t = options.iter().find_map(|o| fill(o, cast, f))?;
    let name = cast
        .get(role)
        .map(Value::to_js_string)
        .unwrap_or_else(|| role.to_string());
    Some(vec![
        part("<", "text"),
        part(name, if role == "me" { "me" } else { "text" }),
        part(format!("> {t}"), "text"),
    ])
}

/// `/^([^\s:]+): (.*)$/`: a role, ": " and the rest of the line (which `.` does not cross line
/// terminators in).
fn role_line(l: &str) -> Option<(String, String)> {
    let name_end = l
        .char_indices()
        .find(|(_, c)| crate::js::is_js_whitespace(*c) || *c == ':')
        .map_or(l.len(), |(i, _)| i);
    if name_end == 0 {
        return None;
    }
    let rest = l[name_end..].strip_prefix(": ")?;
    if rest.contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
        return None;
    }
    Some((l[..name_end].to_string(), rest.to_string()))
}

/// A skin's own conversation, written as text, as lines.
fn own_lines(t: &Value) -> Vec<Value> {
    t.to_js_string()
        .split('\n')
        .filter(|l| !js_trim(l).is_empty())
        .map(|l| match role_line(l) {
            Some((role, said)) => Value::Arr(vec![Value::Str(role), Value::Str(said)]),
            None => Value::str(l),
        })
        .collect()
}

/// The cast and the conversations of `libraries` (in order) and of the skin's own parameters,
/// merged by key.
fn merge(libraries: &[Value], p: &Obj) -> (Obj, Vec<Value>) {
    let mut cast = Obj::new();
    let mut keyed: IndexMap<String, Vec<Value>> = IndexMap::new();
    for lib in libraries {
        let Value::Obj(lib) = lib else { continue };
        if let Value::Obj(c) = lib.at("cast") {
            for (role, name) in c.entries() {
                if let Value::Str(_) = name {
                    cast.set(role.clone(), name.clone());
                }
            }
        }
        let Value::Obj(convs) = lib.at("conversations") else {
            continue;
        };
        for (key, conv) in convs.entries() {
            let lines = match conv {
                Value::Str(_) => Some(vec![conv.clone()]),
                Value::Arr(a) => Some(a.clone()),
                _ => None,
            };
            if let Some(lines) = lines {
                keyed.insert(key.clone(), lines);
            }
        }
    }
    if let Value::Obj(own) = p.at("conversations") {
        for (key, t) in own.entries() {
            keyed.insert(key.clone(), own_lines(t));
        }
    }
    if let Value::Arr(drop) = p.at("drop") {
        for key in drop {
            keyed.shift_remove(&key.to_js_string());
        }
    }
    (cast, keyed.into_values().flatten().collect())
}

/// Deterministic per-line "random" pause in [PAUSE_MIN_S, PAUSE_MAX_S].
fn pause_for(i: usize) -> f64 {
    let mut x = ((i as u32).wrapping_add(1)).wrapping_mul(0x9e37_79b1);
    x = (x ^ (x >> 15)).wrapping_mul(0x85eb_ca77);
    (PAUSE_MIN_S + (x ^ (x >> 13)) % (PAUSE_MAX_S - PAUSE_MIN_S + 1)) as f64
}

/// The text a line asks with, before its placeholders are filled: whether it is a question does
/// not depend on the session.
fn written(line: &Value) -> String {
    match line {
        Value::Str(s) => s.clone(),
        Value::Arr(a) if !a.is_empty() => {
            if a[0].is_plain_object() {
                a.iter()
                    .map(|p| match p.get("text") {
                        Value::Str(s) if p.is_plain_object() => s.clone(),
                        _ => String::new(),
                    })
                    .collect()
            } else {
                let said = match a.get(1) {
                    Some(Value::Arr(o)) => o.first().cloned().unwrap_or_default(),
                    Some(v) => v.clone(),
                    None => Value::Undefined,
                };
                said.as_str().unwrap_or("").to_string()
            }
        }
        _ => String::new(),
    }
}

/// What the chat plays at `now` (seconds).
pub struct Played {
    /// Every message of one cycle that applies, as styled parts, in order.
    pub script: Vec<Vec<Part>>,
    /// The `rows` most recent at `now`, oldest first (none when nothing applies).
    pub messages: Vec<Vec<Part>>,
    /// The seconds one cycle takes.
    pub cycle: f64,
}

/// Every line of the conversations has its moment in the cycle, whether it applies now or not: a
/// line that does not apply (a fact it names is not known) leaves the message before it showing
/// for its moment. So a condition that flips shows or hides that one line, and the chat does not
/// jump to another place in its cycle.
pub fn play_chat(f: &Obj, libraries: &[Value], p: &Obj, now: f64, rows: f64) -> Played {
    let mut all_libs = vec![metrics_library(f)];
    all_libs.extend(libraries.iter().cloned());
    let (mut cast, lines) = merge(&all_libs, p);
    let me = if f.at("model").truthy() {
        f.at("model").clone()
    } else {
        Value::str("Claude")
    };
    cast.set("me", me);
    let all: Vec<Option<Vec<Part>>> = lines.iter().map(|l| message(l, &cast, f)).collect();
    let applies: Vec<usize> = (0..all.len()).filter(|&i| all[i].is_some()).collect();
    let script: Vec<Vec<Part>> = applies
        .iter()
        .map(|&i| all[i].clone().unwrap_or_default())
        .collect();
    if script.is_empty() {
        return Played {
            script,
            messages: Vec::new(),
            cycle: 0.0,
        };
    }
    let mut at = Vec::new();
    let mut t = 0.0;
    for (i, l) in lines.iter().enumerate() {
        at.push(t);
        t += if js_trim(&written(l)).ends_with('?') {
            ANSWER_DELAY_S
        } else {
            pause_for(i)
        };
    }
    let pos = ((now % t) + t) % t;
    let mut idx = 0;
    while idx + 1 < lines.len() && at[idx + 1] <= pos {
        idx += 1;
    }
    // The latest line at or before `idx` that applies; before the first, the cycle's last one.
    let mut k = applies.len() as i64 - 1;
    while k >= 0 && applies[k as usize] > idx {
        k -= 1;
    }
    if k < 0 {
        k = applies.len() as i64 - 1;
    }
    let n = script.len() as i64;
    let mut messages = Vec::new();
    let mut i = rows - 1.0;
    while i >= 0.0 {
        let j = (((k - i as i64) % n) + n) % n;
        messages.push(script[j as usize].clone());
        i -= 1.0;
    }
    Played {
        script,
        messages,
        cycle: t,
    }
}

const WRAP_INDENT: &str = " ";

/// `text.split(/( +)/)`: runs of spaces and the text between them, empty pieces dropped.
fn space_runs(s: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut spaces = false;
    for c in s.chars() {
        let is_space = c == ' ';
        if is_space != spaces && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
        spaces = is_space;
        cur.push(c);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Word-wraps one message (styled parts) into lines of at most `w` columns: break at spaces, and
/// split a word only when it alone is wider than the line. Each continuation line starts with one
/// space.
pub fn wrap_message(parts: &[Part], w: f64) -> Vec<Vec<Part>> {
    struct Wrap {
        lines: Vec<Vec<Part>>,
        used: f64,
        start: f64,
    }
    impl Wrap {
        fn push(&mut self, text: String, role: &str) {
            self.used += vlen(&text) as f64;
            self.lines
                .last_mut()
                .expect("a line")
                .push(part(text, role));
        }
        fn newline(&mut self) {
            self.lines.push(Vec::new());
            self.used = 0.0;
            self.push(WRAP_INDENT.into(), "text");
            self.start = self.used;
        }
    }
    let mut tokens: Vec<(String, String)> = Vec::new();
    for p in parts {
        for t in space_runs(&p.text) {
            tokens.push((t, p.role.clone()));
        }
    }
    let mut st = Wrap {
        lines: vec![Vec::new()],
        used: 0.0,
        start: 0.0,
    };
    for (text, role) in tokens {
        if text.chars().all(|c| c == ' ') {
            if st.used > st.start && st.used + (vlen(&text) as f64) < w {
                st.push(text, &role);
            } else if st.used > st.start {
                st.newline();
            }
            continue;
        }
        if st.used > st.start && st.used + vlen(&text) as f64 > w {
            st.newline();
        }
        let mut rest: Vec<char> = text.chars().collect();
        while vlen(&rest.iter().collect::<String>()) as f64 > w - st.used {
            let room = (w - st.used).max(1.0) as usize;
            let take = room.min(rest.len());
            st.push(rest[..take].iter().collect(), &role);
            rest = rest[take..].to_vec();
            st.newline();
        }
        if !rest.is_empty() {
            st.push(rest.iter().collect(), &role);
        }
    }
    st.lines
        .into_iter()
        .filter(|l| l.iter().any(|p| !js_trim(&p.text).is_empty()))
        .collect()
}

/// The running model's name in the colour of its effort level; "rainbow" drifts one colour a
/// second.
fn effort_name(name: &str, level: &Value, now: f64, p: &Obj, text_rgb: Rgb) -> String {
    let spec = match (level.as_str(), p.at("effort_colors")) {
        (Some(l), Value::Obj(o)) => o.get(l).cloned(),
        _ => None,
    };
    let rainbow = p.at("rainbow").as_arr().cloned().unwrap_or_default();
    if spec.as_ref().and_then(Value::as_str) == Some("rainbow") && !rainbow.is_empty() {
        let n = rainbow.len() as f64;
        return name
            .chars()
            .enumerate()
            .map(|(i, ch)| {
                let at = ((i as f64 + now.floor()) % n) as usize;
                let rgb = rainbow.get(at).and_then(rgb_of).unwrap_or(text_rgb);
                format!("{}{ch}", fg_esc(rgb))
            })
            .collect();
    }
    let rgb = spec
        .filter(Value::truthy)
        .and_then(|s| rgb_of(&s))
        .unwrap_or(text_rgb);
    format!("{}{name}", fg_esc(rgb))
}

/// What the chat's messages are painted with.
pub struct Paint<'a> {
    pub width: f64,
    pub height: f64,
    pub params: &'a Obj,
    pub level: Value,
    pub now: f64,
    pub surface: Rgb,
    pub strip: Rgb,
    pub text_rgb: Rgb,
}

/// `messages` painted into `height` lines of exactly `width` columns: wrapped to the strip, the
/// newest at the bottom, on the strip's background with one column of padding each side.
pub fn paint_chat(messages: &[Vec<Part>], o: &Paint) -> Vec<String> {
    let inner = (o.width - 2.0).max(0.0);
    let mut lines: Vec<Vec<Part>> = if inner > 0.0 {
        let all: Vec<Vec<Part>> = messages
            .iter()
            .flat_map(|m| wrap_message(m, inner))
            .collect();
        // `.slice(-height)`, which keeps everything at a height of 0.
        let keep = crate::nodes::paint::count(o.height);
        if keep > 0 && keep < all.len() {
            all[all.len() - keep..].to_vec()
        } else {
            all
        }
    } else {
        Vec::new()
    };
    while (lines.len() as f64) < o.height {
        lines.insert(0, Vec::new());
    }
    let p = o.params;
    let system = rgb_of(p.at("system_color"));
    let accent = rgb_of(p.at("accent_color"));
    lines
        .iter()
        .map(|line| {
            if o.width < 2.0 {
                return blank(o.width);
            }
            let mut s = String::new();
            let mut used = 0.0;
            for pt in line {
                if pt.role == "me" {
                    s += &effort_name(&pt.text, &o.level, o.now, p, o.text_rgb);
                } else {
                    let rgb = match pt.role.as_str() {
                        "system" => system,
                        "accent" => accent,
                        _ => None,
                    }
                    .unwrap_or(o.text_rgb);
                    s += &fg_esc(rgb);
                    s += &pt.text;
                }
                used += vlen(&pt.text) as f64;
            }
            format!(
                "{} {s}{} {}\x1b[39m",
                bg_esc(o.strip),
                blank(inner - used),
                bg_esc(o.surface)
            )
        })
        .collect()
}

pub fn draw(l: Leaf) -> Vec<String> {
    let f = metric_facts(l.values);
    let libraries: Vec<Value> = match l.script.get("conversations") {
        Value::Arr(a) => a.clone(),
        _ => Vec::new(),
    };
    let now = l.ctx.now;
    // A blank bar (the frame shown before a session's first) has no facts to talk about.
    let messages = if l.ctx.blank {
        Vec::new()
    } else {
        play_chat(&f, &libraries, l.params, now, l.height).messages
    };
    let bg = l.r.p.at("background");
    let strip = if bg.truthy() && bg.as_str() != Some("none") {
        l.surface
    } else {
        STRIP
    };
    paint_chat(
        &messages,
        &Paint {
            width: l.width,
            height: l.height,
            params: l.params,
            level: f.at("effort").clone(),
            now,
            surface: l.surface,
            strip,
            text_rgb: paint_rgb(l.color, 0.0).unwrap_or([255.0, 255.0, 255.0]),
        },
    )
}

/// The conversation libraries' references a chat node names (for the script pass).
pub fn libraries(p: &Obj) -> Vec<String> {
    match p.at("libraries") {
        Value::Arr(a) => a
            .iter()
            .filter_map(|x| x.as_str().map(String::from))
            .collect(),
        _ => Vec::new(),
    }
}
