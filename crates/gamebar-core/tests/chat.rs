//! The chat: a platform visual that plays conversations. The platform's metrics library (questions
//! and answers about the session's metrics) always plays; a skin drops, changes or adds
//! conversations by key. Ported from test/kit/chat.test.mjs. Left out: the parts that run
//! conversation libraries through the script host and the daemon's render (scripts and
//! render-core are not part of this port); a library's output is passed to the chat directly
//! instead, as the script pass hands it over.

mod common;

use std::collections::BTreeSet;

use common::{Opts, TestHost, draw, j, load, obj};
use gamebar_core::chat::{conversations, facts};
use gamebar_core::js::{Obj, Value, json_parse};
use gamebar_core::nodes::kind_of;
use gamebar_core::nodes::visuals::chat::{Part, play_chat, wrap_message};
use gamebar_core::text::vlen;

/// A session's metric values, as the producers emit them.
const RAW: &str = r##"{
  "model.name": "Opus 5.5", "model.effort": "high", "model.window": "1M", "model.mode": [["thinking", "on"], ["fast", "off"]],
  "model.permission": "auto", "model.style": "default", "advisor.model": "Opus 4.8",
  "context.hp": 78, "ratelimit.5h": 64, "ratelimit.7d": 31, "usage.reset5h": 7980, "usage.reset7d": 273600,
  "health.headroom": 36, "cost.total": 1.83,
  "session.title": "status bar themes", "sys.session": 21300, "loc.cwd": { "text": "claude-game-bar", "url": "file:///work/claude-game-bar" },
  "loc.added": 185, "loc.removed": 62, "git.branch": { "text": "main", "url": null },
  "git.status": 3, "git.behind": 2, "git.ahead": 3, "pr.state": { "text": "#1234", "url": "https://example.test/pull/1234" },
  "act.geiger": [0, 0.25, 0.5, 1, 0.75, 1, 0.5, 0.6, 0.3, 0.1, 0.4, 1, 0.8, 0.4], "act.agents": 2,
  "act.subagents": [["hook events", "2m13s"], ["find configs", "12s"]], "act.tasks": [2, 5],
  "act.tasklist": [{ "status": "completed", "text": "render engine" }, { "status": "in_progress", "text": "statusline values" },
    { "status": "pending", "text": "hook bus" }, { "status": "pending", "text": "installer" }],
  "act.errors": 0, "sys.ram": 47, "sys.cpu": 12, "sys.cores": [0.12, 0.30, 0.08, 0.95, 0.45, 0.18, 0.62, 0.22],
  "sys.disk": 63, "sys.clock": 51780, "sys.zombies": 3, "save.leanctx": 8300, "save.lingua": 1200, "save.leanctx.share": 63
}"##;

fn raw() -> Obj {
    obj(RAW)
}

fn with(mut values: Obj, key: &str, v: Value) -> Obj {
    values.set(key, v);
    values
}

/// The chat's parameters: its defaults with `given` laid over them.
fn params(given: &str) -> Obj {
    let chat = kind_of("chat").unwrap();
    let mut p = Obj::new();
    for (k, s) in &chat.schema {
        p.set(*k, s.default.clone());
    }
    for (k, v) in obj(given).entries() {
        p.set(k.clone(), v.clone());
    }
    p
}

fn text_of(parts: &[Part]) -> String {
    parts.iter().map(|p| p.text.as_str()).collect()
}

/// Every message the chat plays in one cycle of its conversations.
fn all_text(values: &Obj, libraries: &[Value], given: &str) -> Vec<String> {
    play_chat(&facts(values), libraries, &params(given), 0.0, 1.0)
        .script
        .iter()
        .map(|m| text_of(m))
        .collect()
}

fn cycle_of(values: &Obj, given: &str) -> f64 {
    play_chat(&facts(values), &[], &params(given), 0.0, 1.0).cycle
}

#[test]
fn the_chat_is_a_platform_visual() {
    let chat = kind_of("chat").expect("a kind");
    assert!(!chat.container, "the chat is a visual a skin names by kind");
    assert_eq!(
        chat.accepts,
        Some(&["conversation"][..]),
        "it shows conversations"
    );
    let s = gamebar_core::nodes::visuals::chat::size();
    assert!(
        s.min <= s.nat && s.rows >= 1.0 && s.min_rows <= s.rows,
        "it reports its widths and rows"
    );
    let p = params(r#"{"libraries":["minecraft:conversations/x.js"]}"#);
    let libs = chat.libraries(&p).expect("a chat names libraries");
    assert_eq!(
        libs.idx(0).as_str(),
        Some("minecraft:conversations/x.js"),
        "it names the conversation libraries a skin gave it"
    );
}

#[test]
fn the_metrics_library() {
    let lib = conversations(&facts(&raw()));
    let convs = lib
        .get("conversations")
        .as_obj()
        .expect("its conversations by key");
    assert!(lib.get("cast").as_obj().is_some(), "it returns its cast");
    assert!(
        convs.has("ctx.ask") && convs.has("ctx.answer"),
        "context is asked and answered"
    );
    let f = Value::Obj(facts(&raw()));
    assert_eq!(
        j(&f),
        j(&json_parse(&j(&f)).unwrap()),
        "its facts travel as JSON"
    );
    let fam = facts(&Obj::new()).at("family").clone();
    let fam: Vec<String> = fam
        .as_arr()
        .unwrap()
        .iter()
        .map(|m| m.as_str().unwrap().to_string())
        .collect();
    let unique: BTreeSet<&String> = fam.iter().collect();
    assert!(
        fam.len() >= 3 && unique.len() == fam.len(),
        "the family lists each model once: {fam:?}"
    );
    assert!(fam.iter().all(|m| !m.is_empty() && m.trim() == m));
    let ff = facts(&raw());
    let fs = |k: &str| ff.at(k).as_str().unwrap_or("").to_string();
    assert_eq!(
        [
            fs("cost"),
            fs("reset5h"),
            fs("reset7d"),
            fs("uptime"),
            fs("tasks")
        ],
        ["$1.83", "2h13m", "3d4h", "5h55m", "2/5"],
        "the facts of raw values are the bar's formatted strings"
    );
    assert_eq!(fs("clock"), "14:23");
    assert_eq!(
        ff.at("hour").as_num(),
        Some(14.0),
        "a clock of 51780 seconds says 14:23 and hour 14"
    );
    assert_eq!(ff.at("removed").as_num(), Some(62.0));
    assert_eq!(
        ff.at("added").as_num(),
        Some(185.0),
        "the lines removed come from loc.removed"
    );
    assert_eq!(
        (fs("saved"), fs("lingua")),
        ("8.3k 63%".into(), "1.2k".into()),
        "a saving says its tokens and share"
    );

    let at80 = with(raw(), "context.hp", Value::Num(80.0));
    let cycle = cycle_of(&at80, "{}");
    let mut heard = false;
    let mut t = 0.0;
    while t <= cycle && !heard {
        let played = play_chat(&facts(&at80), &[], &params("{}"), t, 1.0);
        heard = played
            .messages
            .iter()
            .any(|m| text_of(m).contains("context 80%"));
        t += 1.0;
    }
    assert!(
        heard,
        "with context at 80 %, a line about it plays within one cycle ({cycle}s)"
    );

    let all = all_text(&raw(), &[], "{}").join("\n");
    let expected = [
        "status bar themes",
        "claude-game-bar",
        "main",
        "3 files changed",
        "high",
        "thinking is on",
        "fast mode off",
        "auto mode",
        "Opus 4.8",
        "78% full",
        "1M",
        "64%",
        "2h13m",
        "31%",
        "3d4h",
        "36%",
        "$1.83",
        "185 lines added",
        "62 removed",
        "#1234",
        "2 subagents",
        "hook events",
        "2m13s",
        "2/5",
        "statusline values",
        "hook bus",
        "render engine",
        "no failed tool calls",
        "3 commits to push",
        "2 new commits",
        "12% on 8 cores",
        "95%",
        "RAM 47%",
        "disk 63%",
        "3 bash processes",
        "busy 54%",
        "8.3k",
        "1.2k",
        "5h55m",
        "14:23",
    ];
    let missing: Vec<&str> = expected
        .iter()
        .copied()
        .filter(|x| !all.contains(x))
        .collect();
    assert!(
        missing.is_empty(),
        "every session fact is said (missing: {missing:?})"
    );
    for (name, vals) in [
        ("full", raw()),
        ("sparse", obj(r#"{"model.name":"Opus 5.5"}"#)),
        ("empty", Obj::new()),
    ] {
        let lines = all_text(&vals, &[], "{}");
        assert!(
            !lines.iter().any(|l| l.contains('{') || l.contains('}')),
            "{name} session: no unfilled placeholders"
        );
        let dangling: Vec<&String> = lines
            .iter()
            .enumerate()
            .filter(|(i, l)| {
                l.trim().ends_with('?') && !lines.get(i + 1).is_some_and(|n| n.starts_with('<'))
            })
            .map(|(_, l)| l)
            .collect();
        assert!(
            dangling.is_empty(),
            "{name} session: every question gets a reply ({dangling:?})"
        );
    }
    let lines = all_text(&raw(), &[], "{}");
    assert!(
        lines.iter().any(|l| l.starts_with("<Opus 5.5> ")),
        "the running model speaks as itself"
    );
    let cast = conversations(&facts(&raw()))
        .get("cast")
        .as_obj()
        .unwrap()
        .values()[0]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        lines.iter().any(|l| l.starts_with(&format!("<{cast}> "))),
        "the other speakers come from the cast"
    );
    let sonnet = with(raw(), "model.name", Value::str("Sonnet 9"));
    assert!(
        all_text(&sonnet, &[], "{}")
            .iter()
            .any(|l| l.starts_with("<Sonnet 9> ")),
        "any running model speaks"
    );
}

#[test]
fn timing() {
    let p = params("{}");
    let f = facts(&obj(r#"{"model.name":"Opus 5.5"}"#));
    let last = |t: f64| text_of(&play_chat(&f, &[], &p, t, 1.0).messages[0]);
    let mut gaps: Vec<(bool, i64)> = Vec::new();
    let mut prev = last(0.0);
    let mut since = 0;
    let mut prev_text = prev.clone();
    for t in 1..400 {
        let cur = last(t as f64);
        if cur != prev {
            gaps.push((prev_text.trim().ends_with('?'), t - since));
            since = t;
            prev_text = cur.clone();
            prev = cur;
        }
    }
    let answers: Vec<i64> = gaps.iter().filter(|(q, _)| *q).map(|(_, g)| *g).collect();
    let others: BTreeSet<i64> = gaps.iter().filter(|(q, _)| !*q).map(|(_, g)| *g).collect();
    assert!(
        !answers.is_empty() && answers.iter().all(|g| *g <= 2),
        "answers follow questions within 2s ({answers:?})"
    );
    assert!(others.len() >= 3, "other pauses vary ({others:?})");
}

#[test]
fn a_condition_that_flips() {
    // Ten lines; the fifth names {x}, a fact that comes and goes. Away from its moment the chat
    // shows the same line whether it is known or not.
    let conv: Vec<String> = (0..10)
        .map(|i| {
            if i == 4 {
                "me: x is {x}".to_string()
            } else {
                format!("me: line {i}")
            }
        })
        .collect();
    let keys: Vec<Value> = conversations(&facts(&raw()))
        .get("conversations")
        .as_obj()
        .unwrap()
        .keys()
        .into_iter()
        .map(|k| Value::str(k.clone()))
        .collect();
    let mut p = params("{}");
    let mut c = Obj::new();
    c.set("flip", Value::str(conv.join("\n")));
    p.set("conversations", Value::Obj(c));
    p.set("drop", Value::Arr(keys));
    let say = |f: &Obj, t: f64| text_of(&play_chat(f, &[], &p, t, 1.0).messages[0]);
    let known = with(facts(&raw()), "x", Value::str("here"));
    let unknown = with(facts(&raw()), "x", Value::Null);
    let cycle = play_chat(&known, &[], &p, 0.0, 1.0).cycle;
    assert_eq!(
        play_chat(&unknown, &[], &p, 0.0, 1.0).cycle,
        cycle,
        "the cycle is as long either way"
    );
    let mut differ = Vec::new();
    let mut heard = false;
    let mut t = 0.0;
    while t < cycle {
        let (a, b) = (say(&known, t), say(&unknown, t));
        if a.contains("x is here") {
            heard = true;
            if !b.contains("line 3") {
                differ.push(t);
            }
        } else if a != b {
            differ.push(t);
        }
        t += 1.0;
    }
    assert!(
        heard && differ.is_empty(),
        "only the line's own moment changes (differs at {differ:?})"
    );
}

/// A bar of chat nodes one under another.
fn chat_skin(id: &str, rows: u32, extra: &str) -> String {
    format!(
        "[skin.main]\nroot = \"bar\"\n[element.bar]\nkind = \"list\"\ndirection = \"vertical\"\nchildren = [\"{id}\"]\n\
         [element.{id}]\nkind = \"chat\"\nlibraries = []\nwidth = 70\nmin_width = 70\nrows = {rows}\n{extra}"
    )
}

#[test]
fn a_skin_drops_changes_and_adds_conversations() {
    let asked = |given: &str| {
        all_text(&raw(), &[], given)
            .iter()
            .any(|l| l.contains("how full is your context?"))
    };
    assert!(asked("{}"), "the metrics library asks about context");
    assert!(
        !asked(r#"{"drop":["ctx.ask"]}"#),
        "a skin that drops ctx.ask never plays that conversation"
    );
    let changed = all_text(
        &raw(),
        &[],
        r#"{"conversations":{"ctx.answer":"me: my head is {ctx}% full"}}"#,
    );
    assert!(
        changed
            .iter()
            .any(|l| l == "<Opus 5.5> my head is 78% full")
    );
    assert!(
        !changed.iter().any(|l| l.contains("78% full, out of")),
        "a skin's conversation replaces the library's"
    );
    let added = all_text(
        &raw(),
        &[],
        r#"{"conversations":{"skin.hello":"Ada: hello {me}\nthe server restarts"}}"#,
    );
    assert!(
        added.iter().any(|l| l == "<Ada> hello Opus 5.5")
            && added.iter().any(|l| l == "the server restarts")
    );

    let mut host = TestHost::new();
    let f = load(
        &host,
        &chat_skin(
            "talk",
            6,
            "drop = [\"ctx.ask\"]\nconversations = { \"ctx.answer\" = \"me: from the skin, {ctx}%\" }\n",
        ),
    );
    let cycle = cycle_of(
        &raw(),
        r#"{"drop":["ctx.ask"],"conversations":{"ctx.answer":"me: from the skin, {ctx}%"}}"#,
    );
    let mut filed = Vec::new();
    let mut t = 0.0;
    while t <= cycle {
        let o = Opts {
            width: 200.0,
            rows: f64::INFINITY,
            values: raw(),
            tick: t,
            now: t,
            ..Opts::default()
        };
        filed.extend(draw(&mut host, &f, "main", o).text);
        t += 1.0;
    }
    assert!(
        filed
            .iter()
            .any(|l| l.contains("<Opus 5.5> from the skin, 78%"))
    );
    assert!(
        !filed
            .iter()
            .any(|l| l.contains("how full is your context?")),
        "a skin file's drop list and conversations play"
    );

    let lib = json_parse(r#"[{"conversations":{"ctx.answer":[["me","game wording"]]}}]"#).unwrap();
    let order = all_text(&raw(), lib.as_arr().unwrap(), "{}");
    let i = order
        .iter()
        .position(|l| l.contains("how full is your context?"))
        .expect("asked");
    assert_eq!(
        order[i + 1],
        "<Opus 5.5> game wording",
        "a replaced conversation plays where the one it replaces did"
    );
}

#[test]
fn wrapping() {
    let part = |t: &str, r: &str| Part {
        text: t.into(),
        role: r.into(),
    };
    let msg = vec![
        part("<", "text"),
        part("Opus 5.5", "me"),
        part("> context 78% full, out of 1M", "text"),
    ];
    let one = wrap_message(&msg, 60.0);
    assert_eq!(one.len(), 1);
    assert_eq!(
        text_of(&one[0]),
        "<Opus 5.5> context 78% full, out of 1M",
        "fits on one line when wide"
    );
    let many = wrap_message(&msg, 16.0);
    assert!(
        many.len() > 1 && many.iter().all(|l| vlen(&text_of(l)) <= 16),
        "narrow: each line <= 16 columns"
    );
    let joined = many
        .iter()
        .map(|l| text_of(l))
        .collect::<Vec<_>>()
        .join(" ");
    let squeezed = joined
        .split(' ')
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(
        squeezed, "<Opus 5.5> context 78% full, out of 1M",
        "no words lost or split"
    );
    assert!(!text_of(&many[0]).starts_with(' '));
    assert!(
        many[1..].iter().all(|l| {
            let t = text_of(l);
            t.starts_with(' ') && t.chars().nth(1).is_some_and(|c| !c.is_whitespace())
        }),
        "continuation lines start with one space"
    );
    assert!(
        many[0]
            .iter()
            .any(|p| p.role == "me" && p.text.contains("Opus")),
        "the model name keeps its role"
    );
    let long = wrap_message(&[part("supercalifragilisticexpialidocious", "text")], 10.0);
    assert!(
        long.iter().all(|l| vlen(&text_of(l)) <= 10),
        "a word longer than the line is split"
    );

    // The chat drawn at its natural and minimum widths and at 30: every line exactly as wide, and
    // messages wrap instead of being cut.
    let mut host = TestHost::new();
    let s = gamebar_core::nodes::visuals::chat::size();
    for width in [s.nat, s.min, 30.0] {
        let f = load(
            &host,
            "[skin.s]\nroot = \"c\"\n[element.c]\nkind = \"chat\"\n",
        );
        let o = Opts {
            width,
            rows: 6.0,
            values: raw(),
            now: 1005.0,
            ..Opts::default()
        };
        let d = draw(&mut host, &f, "s", o);
        assert_eq!(d.fit.width, width);
        assert_eq!(d.lines.len(), 6);
        assert!(
            d.lines.iter().all(|l| vlen(l) as f64 == width),
            "at {width} columns every line is as wide"
        );
        assert!(
            !d.lines.join("").contains('…'),
            "and messages wrap instead of being cut"
        );
    }
}
