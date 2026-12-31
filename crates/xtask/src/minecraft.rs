//! Tests of `skins/minecraft`: what the hearts and the hunger count, which slot is in the hand and
//! what the chat says.

use gamebar_core::glyph_sets::GlyphSets;
use gamebar_core::metrics::value::{MetricValue, Values};
use gamebar_core::text::strip_ansi;

use crate::frames::{Skin, items, show, task};
use crate::golden::repository;
use crate::play::play_resized;

const WHITE: &str = "38;2;255;255;255";

fn minecraft() -> Skin {
    Skin::open(&repository().join("skins/minecraft")).unwrap()
}

/// The lines, with their colours, of each quarter of a second.
fn frames(
    size: impl Fn(u32) -> (usize, usize),
    glyphs: GlyphSets,
    steps: &[(Values, u32)],
) -> Vec<Vec<String>> {
    let mut all = Vec::new();
    play_resized(&minecraft(), size, glyphs, steps, |_, lines| {
        all.push(lines);
    });
    all
}

/// The lines, with their colours, at the end of each of `steps`.
fn lines_after(size: (usize, usize), steps: &[(Values, u32)]) -> Vec<Vec<String>> {
    let all = frames(|_| size, GlyphSets::default(), steps);
    let ends = steps.iter().scan(0, |end, (_, seconds)| {
        *end += 4 * *seconds as usize;
        Some(*end - 1)
    });
    ends.map(|end| all[end].clone()).collect()
}

/// The messages that were seen in the chat while `steps` followed one another, in their order.
fn chat(steps: &[(Values, u32)]) -> Vec<String> {
    let mut said: Vec<String> = Vec::new();
    // So wide that no message takes two rows.
    for line in frames(|_| (300, 5), GlyphSets::default(), steps).concat() {
        let line = strip_ansi(&line);
        // The rest of the skin is in the middle.
        let line: String = line.chars().take(100).collect();
        let line = line.trim();
        if !line.is_empty() && !said.iter().any(|old| old == line) {
            said.push(line.into());
        }
    }
    said
}

/// A session in which nothing happens, with `more`.
fn session(more: impl IntoIterator<Item = (&'static str, MetricValue)>) -> Values {
    let family = [
        ("opus", "Opus 5"),
        ("sonnet", "Sonnet 5"),
        ("haiku", "Haiku 5"),
    ];
    let still = [
        ("model.name", MetricValue::text("Opus 5")),
        ("model.family", items("name", &family)),
        ("context.used", MetricValue::Percent(40.0)),
        ("limits.per5h", MetricValue::Percent(30.0)),
        ("activity.errors", MetricValue::Count(3.0)),
        ("git.branch", MetricValue::text("main")),
        ("git.ahead", MetricValue::Count(2.0)),
        ("agents.list", items("label", &[])),
    ];
    still.into_iter().chain(more).collect()
}

/// A session with one task.
fn with_task(status: &str) -> Values {
    let task = task("1", status, "Fix the door");
    session([("tasks.list", MetricValue::Items(vec![task]))])
}

#[test]
fn hearts_are_what_is_left_of_the_limit_and_hunger_of_the_context() {
    let percent = MetricValue::Percent;
    for (limit, context, hearts, hunger) in [
        (0.0, 100.0, 10, 0),
        (30.0, 60.0, 7, 4),
        (80.0, 10.0, 2, 9),
        (100.0, 0.0, 0, 10),
    ] {
        let values = [
            ("limits.per5h", percent(limit)),
            ("context.used", percent(context)),
        ];
        let lines = &lines_after((80, 5), &[(session(values), 1)])[0];
        let status = strip_ansi(&lines[0]);
        let marks: String = status.chars().filter(|c| "♥♡🍖🦴".contains(*c)).collect();
        let hearts = "♥".repeat(hearts) + &"♡".repeat(10 - hearts);
        let hunger = "🦴".repeat(10 - hunger) + &"🍖".repeat(hunger);
        assert_eq!(marks, hearts + &hunger, "{limit} {context}");
    }
}

/// What is in the slot in the hand, the one between two white lines.
fn held(lines: &[String]) -> String {
    let slots = lines.iter().find(|line| line.contains('⏳')).unwrap();
    let mut slots = slots.split('┃');
    let mut before = slots.next().unwrap();
    // The colour stands before the line that is drawn in it, unless it was set already.
    let mut color = String::new();
    for slot in slots {
        if let Some((_, last)) = before.rsplit_once("38;2;") {
            color = format!("38;2;{}", last.split(['m', ' ']).next().unwrap());
        }
        if color.starts_with(WHITE) {
            return strip_ansi(slot).trim().into();
        }
        before = slot;
    }
    panic!("no slot is held");
}

#[test]
fn the_slot_of_what_just_happened_is_in_the_hand() {
    let of = |flash: &str| {
        let flash = ("reaction.flash", MetricValue::Enum(flash.into()));
        session([flash])
    };
    let steps = ["ouch", "kill", "evl", "dead"].map(|flash| (of(flash), 1));
    let after = lines_after((80, 5), &steps);
    let held: Vec<String> = after.iter().map(|lines| held(lines)).collect();
    for (held, emoji) in held.iter().zip(["💥", "🧱", "🏆", "⏳"]) {
        assert!(held.contains(emoji), "{held:?} {emoji}");
    }
}

#[test]
fn each_slot_has_its_turn_however_many_there_are() {
    for (width, count) in [(58, 7), (68, 8), (80, 9)] {
        let steps: Vec<_> = (0..count).map(|_| (session([]), 7)).collect();
        let after = lines_after((width, 5), &steps);
        let mut held: Vec<String> = after.iter().map(|lines| held(lines)).collect();
        held.sort();
        held.dedup();
        assert_eq!(held.len(), count, "{width}: {held:?}");
    }
}

#[test]
fn the_chat_tells_what_happens() {
    let agents = |all: &[(&str, &str)]| ("agents.list", items("label", all));
    let percent = MetricValue::Percent;
    let count = MetricValue::Count;
    for (more, message) in [
        (
            vec![("activity.errors", count(4.0))],
            "Opus 5 was slain by Zombie",
        ),
        (
            vec![agents(&[("a", "reviewer")])],
            "reviewer joined the game",
        ),
        (
            vec![("git.ahead", count(0.0))],
            "<Opus 5> nothing left to push. all my loot is in the chest",
        ),
        (
            vec![("git.pr", MetricValue::Enum("open".into()))],
            "<Opus 5> a pull request is open. who wants to trade?",
        ),
        (
            vec![("context.used", percent(80.0))],
            "<Sonnet 5> Opus 5 eat something, your context is at 80%",
        ),
        (
            vec![("context.used", percent(5.0))],
            "<Opus 5> ate a golden apple. my head is clear again",
        ),
        (
            vec![("limits.per5h", percent(90.0))],
            "<Haiku 5> Opus 5 drink a potion!! 5h limit at 90%",
        ),
        (
            vec![("limits.per5h", percent(1.0))],
            "Opus 5 slept in a bed. the hearts are back",
        ),
        (
            vec![("model.name", MetricValue::text("Haiku 5"))],
            "Haiku 5 joined the game",
        ),
    ] {
        // What was so from the start is no news.
        let from_start = chat(&[(session(more.clone()), 4)]);
        assert!(!from_start.iter().any(|m| m == message), "{from_start:?}");
        // The pull request is news only after half a minute.
        let said = chat(&[(session([]), 35), (session(more), 3)]);
        assert!(said.iter().any(|m| m == message), "{message}: {said:?}");
    }
    let agent = agents(&[("a", "reviewer")]);
    let said = chat(&[(session([agent.clone()]), 3), (session([agents(&[])]), 3)]);
    assert!(
        said.iter().any(|m| m == "reviewer left the game"),
        "{said:?}"
    );
    // A list that is missing for a while says nothing of the agents.
    let mut missing = session([]);
    missing.shift_remove("agents.list");
    let there = session([agent]);
    let at_first = [(missing.clone(), 4), (there.clone(), 3)];
    let between = [(there.clone(), 3), (missing, 3), (there, 3)];
    for steps in [&at_first[..], &between[..]] {
        let said = chat(steps);
        assert!(!said.iter().any(|m| m.contains("reviewer")), "{said:?}");
    }
    // A limit that is not known is not one that is back.
    let unknown = Values::from_iter([("model.name", MetricValue::text("Opus 5"))]);
    let said = chat(&[(session([]), 3), (unknown, 3)]);
    assert!(!said.iter().any(|m| m.contains("the hearts")), "{said:?}");
}

#[test]
fn a_pull_request_that_is_found_late_is_no_news() {
    let open = ("git.pr", MetricValue::Enum("open".into()));
    let said = chat(&[(session([]), 10), (session([open]), 40)]);
    assert!(!said.iter().any(|m| m.contains("pull request")), "{said:?}");
}

#[test]
fn the_running_model_does_not_talk_to_itself() {
    let long = ("model.name", MetricValue::text("Opus 5 (1M context)"));
    let said = chat(&[(session([long]), 60)]);
    assert!(
        !said.iter().any(|m| m.starts_with("Opus 5 joined")),
        "{said:?}"
    );
    assert!(!said.iter().any(|m| m.starts_with("<Opus 5> ")), "{said:?}");
}

#[test]
fn a_task_is_announced_once_when_it_is_done() {
    let message = "Opus 5 has made the advancement [Fix the door]";
    let steps = [(with_task("pending"), 3), (with_task("completed"), 3)];
    let last = &lines_after((300, 5), &steps)[1];
    let times = last
        .iter()
        .filter(|line| strip_ansi(line).contains(message));
    assert_eq!(times.count(), 1);
    let steps = [
        (with_task("pending"), 3),
        (session([]), 3),
        (with_task("completed"), 3),
    ];
    assert!(chat(&steps).iter().any(|m| m == message));
    // Done before the session was looked at, and gone and back again.
    let steps = [
        (with_task("completed"), 3),
        (session([]), 3),
        (with_task("completed"), 3),
    ];
    assert!(!chat(&steps).iter().any(|m| m == message));
}

#[test]
fn the_players_talk_while_nothing_happens() {
    let known = session([
        ("project.folder", MetricValue::text("house")),
        ("git.branch", MetricValue::text("main")),
        ("git.added", MetricValue::Count(12.0)),
        ("git.removed", MetricValue::Count(3.0)),
        ("session.cost", MetricValue::Money(1.5)),
        ("session.duration", MetricValue::Duration(4000.0)),
        ("limits.reset5h", MetricValue::Duration(7500.0)),
        ("limits.per7d", MetricValue::Percent(20.0)),
        ("system.clock", MetricValue::Time(80_000.0)),
    ]);
    let said = chat(&[(known, 400)]);
    for message in [
        "<Opus 5> house. it's going well",
        "<Opus 5> 12 blocks placed, 3 mined",
        "<Opus 5> $1.50. worth it",
        "<Opus 5> 5h limit at 30%, back in 2h05m",
        "<Opus 5> we've been at it for 1h06m",
        "<Haiku 5> it's getting dark",
    ] {
        assert!(said.iter().any(|m| m == message), "{message}: {said:?}");
    }
    let speaks = |name: &str| said.iter().any(|m| m.starts_with(&format!("<{name}> ")));
    assert!(
        ["Opus 5", "Sonnet 5", "Haiku 5"].into_iter().all(speaks),
        "{said:?}"
    );
    // Without anything known they still find something to say.
    let said = chat(&[(Values::default(), 60)]);
    assert!(said.len() > 3, "{said:?}");
}

#[test]
fn old_messages_go_away() {
    // Higher than the surface ever is, so that all of them are seen.
    let lines = &lines_after((300, 40), &[(session([]), 200)])[0];
    let messages = lines.iter().filter(|line| {
        let left: String = strip_ansi(line).chars().take(100).collect();
        !left.trim().is_empty()
    });
    assert_eq!(messages.count(), 12);
}

#[test]
fn what_is_not_known_is_not_shown_as_nothing_used() {
    let lines = &lines_after((80, 5), &[(Values::default(), 1)])[0];
    let status = strip_ansi(&lines[0]);
    assert!(!status.contains(['♥', '♡', '🍖', '🦴']), "{status}");
    assert_eq!(level(&lines[1]), ("-".into(), 0));
}

/// What stands in the middle of the line of experience, and how many of its cells are full.
fn level(line: &str) -> (String, usize) {
    let text = strip_ansi(line).replace('━', "").trim().to_owned();
    let full = line
        .split("\x1b[")
        .filter_map(|part| part.strip_prefix("38;2;128;255;32m"));
    (text, full.map(|part| part.matches('━').count()).sum())
}

#[test]
fn the_experience_fills_its_line_from_end_to_end() {
    // Of 73 columns the level takes 5.
    for (used, full) in [(0.0, 0), (25.0, 17), (50.0, 34), (75.0, 51), (100.0, 68)] {
        let week = ("limits.per7d", MetricValue::Percent(used));
        let lines = &lines_after((80, 5), &[(session([week]), 1)])[0];
        assert_eq!(level(&lines[1]), (format!("{used}"), full));
    }
}

#[test]
fn one_row_says_what_is_used() {
    let week = ("limits.per7d", MetricValue::Percent(20.0));
    let line = &lines_after((80, 1), &[(session([week]), 1)])[0][0];
    let line = strip_ansi(line);
    assert!(line.contains("5h 30%"), "{line}");
    assert!(line.contains("ctx 40%"), "{line}");
    assert!(line.contains("7d 20%"), "{line}");
}

#[test]
fn large_values_are_not_cut() {
    let large = session([
        ("limits.reset5h", MetricValue::Duration(17_940.0)),
        ("session.cost", MetricValue::Money(98.76)),
        ("git.changed", MetricValue::Count(1234.0)),
        ("git.added", MetricValue::Count(123_456.0)),
        ("agents.running", MetricValue::Count(12.0)),
        (
            "tasks.progress",
            MetricValue::Ratio {
                done: 12.0,
                total: 34.0,
            },
        ),
        ("activity.errors", MetricValue::Count(1000.0)),
        ("system.cpu", MetricValue::Percent(100.0)),
        ("system.clock", MetricValue::Time(80_000.0)),
    ]);
    let steps = [(large, 1)];
    let words = GlyphSets::named("half,eighths").unwrap();
    let short = [
        "5h", "$99", "1.2k", "123k", "12", "12", "1.0k", "100", "22:13",
    ];
    let full = [
        "4h59m", "$98.76", "1.2k", "123k", "12", "12/34", "1.0k", "100%", "22:13",
    ];
    for (width, texts) in [(80, short), (110, full), (200, full)] {
        for glyphs in [GlyphSets::default(), words] {
            let lines = frames(|_| (width, 5), glyphs, &steps).pop().unwrap();
            let slots = strip_ansi(lines.iter().find(|l| l.contains("22:13")).unwrap());
            let slots: Vec<&str> = slots.split('┃').skip(1).take(9).collect();
            assert!(!slots.concat().contains('…'), "{width}: {slots:?}");
            for (slot, text) in slots.iter().zip(texts) {
                assert!(slot.contains(text), "{width}: {text} {slots:?}");
            }
        }
    }
}

/// The quarters of a second in which another slot comes into the hand, and its mark.
fn changes_of_the_hand(steps: &[(Values, u32)]) -> Vec<(u32, char)> {
    let mut all: Vec<(u32, char)> = Vec::new();
    for (quarter, lines) in (0..).zip(frames(|_| (82, 5), GlyphSets::default(), steps)) {
        let mark = held(&lines).chars().next().unwrap();
        if all.last().is_none_or(|(_, last)| *last != mark) {
            all.push((quarter, mark));
        }
    }
    all
}

#[test]
fn the_hand_moves_every_seven_seconds_and_six_after_an_event() {
    let about = |changes: &[(u32, char)], expected: &[(u32, char)]| {
        assert_eq!(changes.len(), expected.len(), "{changes:?}");
        for ((quarter, mark), (second, expected)) in changes.iter().zip(expected) {
            assert_eq!(mark, expected, "{changes:?}");
            assert!(
                (4 * second..=4 * second + 2).contains(quarter),
                "{changes:?}"
            );
        }
    };
    let quiet = changes_of_the_hand(&[(session([]), 20)]);
    about(&quiet, &[(0, '💎'), (7, '🌿'), (14, '🧱')]);
    // Had it gone on from where it was, the slot of the event would have had two turns.
    let kill = ("reaction.flash", MetricValue::Enum("kill".into()));
    let after = changes_of_the_hand(&[(session([]), 8), (session([kill]), 1), (session([]), 8)]);
    about(&after, &[(0, '💎'), (7, '🌿'), (8, '🧱'), (14, '🐺')]);
}

#[test]
fn another_size_leaves_the_slot_in_the_hand() {
    let size = |quarter| if quarter < 40 { (82, 5) } else { (110, 5) };
    let steps = [(session([]), 12)];
    let frames = frames(size, GlyphSets::default(), &steps);
    let held: Vec<String> = frames.iter().map(|lines| held(lines)).collect();
    assert!(held[38].contains('🌿'), "{held:?}");
    assert!(held[42].contains('🌿'), "{held:?}");
}

#[test]
fn another_branch_is_no_news() {
    let on = |branch: &str, pr: Option<&str>, ahead: f64| {
        let pr = pr.map(|pr| ("git.pr", MetricValue::Enum(pr.into())));
        let git = [
            ("git.branch", MetricValue::text(branch)),
            ("git.ahead", MetricValue::Count(ahead)),
        ];
        session(git.into_iter().chain(pr))
    };
    let is_news = |steps: &[(Values, u32)], part: &str| {
        let said = chat(steps);
        said.iter().any(|m| m.contains(part))
    };
    let open = || (on("a", Some("open"), 2.0), 35);
    assert!(is_news(
        &[open(), (on("a", Some("merged"), 2.0), 3)],
        "The End?"
    ));
    assert!(!is_news(
        &[open(), (on("b", Some("merged"), 2.0), 3)],
        "The End?"
    ));
    assert!(!is_news(&[open(), (on("b", Some("open"), 0.0), 3)], "loot"));
    // It is known a while after the branch.
    let late = [
        (on("a", None, 2.0), 35),
        (on("b", None, 2.0), 5),
        (on("b", Some("open"), 2.0), 3),
    ];
    assert!(!is_news(&late, "who wants to trade?"));
    let mut nowhere = session([
        ("git.pr", MetricValue::Enum("merged".into())),
        ("git.ahead", MetricValue::Count(0.0)),
    ]);
    nowhere.shift_remove("git.branch");
    let lost = [open(), (nowhere.clone(), 3), (nowhere, 3)];
    assert!(!is_news(&lost, "The End?") && !is_news(&lost, "loot"));
    let late = [
        open(),
        (on("b", None, 2.0), 5),
        (on("b", Some("merged"), 2.0), 3),
    ];
    assert!(!is_news(&late, "The End?"));
    let ready = [
        (on("a", Some("draft"), 2.0), 8),
        (on("a", Some("open"), 2.0), 3),
    ];
    assert!(is_news(&ready, "who wants to trade?"));
    // Not to be reached for a while.
    let gone = [
        open(),
        (on("a", None, 2.0), 5),
        (on("a", Some("open"), 2.0), 3),
    ];
    assert!(!is_news(&gone, "who wants to trade?"));
}

#[test]
fn an_answer_has_the_number_of_its_own_moment() {
    let used = |percent| session([("context.used", MetricValue::Percent(percent))]);
    let after = |seconds| chat(&[(used(40.0), seconds), (used(60.0), 10)]);
    // The second after which the question is there.
    let asked = (1..60).find(|s| {
        let said = chat(&[(used(40.0), *s)]);
        said.iter().any(|m| m.contains("how full is your head?"))
    });
    let said = after(asked.unwrap());
    assert!(
        said.iter().any(|m| m.contains("context 60% full")),
        "{said:?}"
    );
    assert!(
        !said.iter().any(|m| m.contains("context 40% full")),
        "{said:?}"
    );
}

#[test]
fn another_size_keeps_the_chat_and_tells_nothing_of_the_time_between() {
    let errors = |n| session([("activity.errors", MetricValue::Count(n))]);
    // Wide, then too narrow for the chat, one row, few slots, and wide again.
    let size = |quarter| match quarter / 4 {
        5..8 => (80, 5),
        8..11 => (80, 1),
        11..14 => (58, 3),
        _ => (300, 5),
    };
    let steps = [(errors(1.0), 9), (errors(2.0), 11), (errors(3.0), 3)];
    let frames: Vec<String> = frames(size, GlyphSets::default(), &steps)
        .iter()
        .map(|lines| strip_ansi(&lines.join("\n")))
        .collect();
    let at = |second: usize| &frames[4 * second + 3];
    assert!(at(4).contains("hey Opus 5!!"), "{}", at(4));
    assert!(!at(7).contains("hey Opus 5!!"), "{}", at(7));
    assert!(at(15).contains("hey Opus 5!!"), "{}", at(15));
    // The second error came while the chat was not there.
    let deaths = ["hit the ground too hard", "tried to swim in lava"];
    assert!(!frames.iter().any(|f| f.contains(deaths[0])));
    assert!(at(22).contains(deaths[1]), "{}", at(22));
}

#[test]
fn a_long_name_leaves_room_for_what_is_said_in_the_narrowest_chat() {
    let named = |name| session([("agents.list", items("label", &[("a", name)]))]);
    for name in [
        "Review the documentation of all skins again",
        "Investigate authentication middleware regressions",
        "a-name-without-any-space-in-it-that-goes-on-and-on",
    ] {
        let lines = &lines_after((113, 5), &[(session([]), 3), (named(name), 2)])[1];
        let left = |line: &String| strip_ansi(line).chars().take(18).collect::<String>();
        let chat: Vec<String> = lines.iter().map(left).collect();
        let words = chat.join(" ");
        let words: Vec<&str> = words.split_whitespace().collect();
        assert!(words.join(" ").contains("joined the game"), "{chat:?}");
    }
}

#[test]
fn an_error_in_the_first_second_is_told() {
    let errors = |n| session([("activity.errors", MetricValue::Count(n))]);
    let said = chat(&[(errors(3.0), 1), (errors(4.0), 4)]);
    let death = "Opus 5 was slain by Zombie";
    assert!(said.iter().any(|m| m == death), "{said:?}");
}

#[test]
fn a_task_that_was_done_while_the_chat_was_hidden_is_no_news() {
    let size = |quarter| {
        if (20..32).contains(&quarter) {
            (80, 5)
        } else {
            (300, 5)
        }
    };
    let steps = [
        (with_task("pending"), 6),
        (with_task("completed"), 1),
        (session([]), 4),
        (with_task("completed"), 4),
    ];
    let frames = frames(size, GlyphSets::default(), &steps).concat();
    let frames = strip_ansi(&frames.join("\n"));
    assert!(!frames.contains("advancement"));
}

#[test]
fn it_is_drawn_at_every_size() {
    let skin = minecraft();
    let sizes = (10..=240)
        .step_by(10)
        .chain(58..=150)
        .flat_map(|w| [1, 2, 3, 4, 5, 9].map(|h| (w, h)));
    for (width, height) in sizes {
        let shown = show(&skin, width, height, None);
        assert_eq!(shown.error, None, "{width}x{height}");
        // Nothing of the hotbar's frame is missing.
        let of = |name: &str| {
            shown
                .rects
                .lines()
                .find(|l| l.contains(&format!(" {name} ")))
        };
        assert_eq!(of("status").is_some(), height > 1, "{width}x{height}");
        assert_eq!(of("level").is_some(), height > 1, "{width}x{height}");
        assert_eq!(of("hotbar").is_some(), height > 2, "{width}x{height}");
        let has_chat = width >= 113 && height > 1;
        assert_eq!(of("chat").is_some(), has_chat, "{width}x{height}");
        if let Some(hotbar) = of("hotbar") {
            assert!(
                !hotbar.contains("shrunk") && !hotbar.contains("dropped"),
                "{width}x{height}: {hotbar}"
            );
        }
    }
}
