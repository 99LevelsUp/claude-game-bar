//! What a text shows, and how it fits its cells.

mod common;

use common::{Skin, values};
use gamebar_core::lua::{Change, Surface};
use gamebar_core::metrics::value::MetricValue::{
    self, Count, Duration, Enum, Money, Percent, Ratio,
};

type Metric = (&'static str, MetricValue);

fn shown(tree: &str, width: usize, height: usize, metrics: &[Metric]) -> Skin {
    let skin = Skin::showing(tree);
    skin.frame_on(&[(Surface::Under, width, height)], values(metrics));
    assert_eq!(skin.error(), "", "{tree}");
    skin
}

fn drawn(props: &str, width: usize, height: usize, metrics: &[Metric]) -> String {
    let skin = shown(&format!("text {{ {props} }}"), width, height, metrics);
    skin.drawn(width, height)
}

#[test]
fn pieces_wrap_as_one_text_in_their_colours() {
    let tree = "text { color = '#040404', spans = {
        { value = 'one t', color = '#010101' }, { value = 'wo thr', color = '#020202' },
        { value = 'ee', link = 'https://example.com' } } }";
    let skin = shown(tree, 6, 3, &[]);
    assert_eq!(skin.drawn(6, 3), "one\ntwo\nthree\n");
    let lines = skin.ansi(6, 3);
    let has = |line: usize, part: &str| assert!(lines[line].contains(part), "{lines:?}");
    has(0, "38;2;1;1;1mone");
    has(1, "38;2;1;1;1mt\u{1b}[38;2;2;2;2mwo");
    has(2, "38;2;2;2;2mthr");
    has(2, "https://example.com");
    has(2, "38;2;4;4;4mee");
}

#[test]
fn a_text_that_does_not_fit_ends_as_it_says() {
    let of = |ellipsis: &str, height| {
        drawn(
            &format!("value = 'one two three four', ellipsis = '{ellipsis}'"),
            7,
            height,
            &[],
        )
    };
    assert_eq!(of("none", 1), "one two\n");
    assert_eq!(of("left", 1), "…e four\n");
    assert_eq!(of("middle", 1), "one…our\n");
    assert_eq!(of("right", 1), "one tw…\n");
    assert_eq!(of("right", 2), "one two\nthree …\n");
    assert_eq!(of("middle", 2), of("right", 2));
    assert_eq!(of("none", 2), "one two\nthree\n");
    assert_eq!(of("left", 2), "… three\nfour\n");
    assert_eq!(of("left", 3), "one two\nthree\nfour\n");
}

#[test]
fn a_moving_text_goes_to_its_end_and_back() {
    let skin = Skin::showing(
        "text { value = 'abcdef', scroll = true, scroll_speed = 1, scroll_pause = 1 }",
    );
    let mut seen = Vec::new();
    for _ in 0..8 {
        skin.frame_on(&[(Surface::Under, 4, 1)], None);
        seen.push(skin.drawn(4, 1).trim_end().to_owned());
    }
    // A second at each end, and one more until the next cell.
    let want = [
        "abcd", "abcd", "bcde", "cdef", "cdef", "bcde", "abcd", "abcd",
    ];
    assert_eq!(seen, want);
    assert_eq!(
        skin.script.counts().calls,
        2,
        "the script had no part in it"
    );
}

#[test]
fn a_moving_text_asks_for_the_frame_that_moves_it() {
    let skin = Skin::showing(
        "grid { column_defs = { 4 }, text { value = 'abcdef', scroll = true, scroll_speed = 4, scroll_pause = 0.5 } }",
    );
    // The first frame is at 1 s.
    skin.frame_on(&[(Surface::Under, 4, 1)], None);
    skin.script.take_change(Surface::Under);
    assert_eq!(skin.script.next_wake(), Some(1.75));
    skin.now.set(0.7);
    skin.frame_on(&[(Surface::Under, 4, 1)], None);
    assert_eq!(skin.script.take_change(Surface::Under), Change::None);
    skin.now.set(0.75);
    skin.frame_on(&[(Surface::Under, 4, 1)], None);
    assert_eq!(skin.script.take_change(Surface::Under), Change::Look);
    assert_eq!(skin.drawn(4, 1), "bcde\n");
    let still = shown("text { value = 'abcd', scroll = true }", 4, 1, &[]);
    assert_eq!(still.script.next_wake(), None);
}

#[test]
fn moving_rows_roll_up_and_start_again() {
    let skin = Skin::showing(
        "text { value = 'one two six ten', scroll = true, scroll_speed = 3, scroll_pause = 1 }",
    );
    let mut seen = Vec::new();
    for _ in 0..6 {
        skin.frame_on(&[(Surface::Under, 3, 2)], None);
        seen.push(skin.drawn(3, 2).replace('\n', " ").trim_end().to_owned());
    }
    assert_eq!(
        seen,
        [
            "one two", "one two", "two six", "six ten", "one two", "one two"
        ]
    );
}

#[test]
fn an_absent_value_takes_no_room() {
    let tree = "grid { row_defs = { 'auto' }, spacing = 1, text { value = 'a' },
        text { value = metrics.context.used, icon = 'C' }, text { value = 'b' },
        text { value = metrics.git.pr, fallback = 'none' },
        text { value = metrics.context.used, fallback = 0 } }";
    assert_eq!(shown(tree, 30, 1, &[]).drawn(30, 1), "a b none 0%\n");
    let there = [
        ("context.used", Percent(42.0)),
        ("git.pr", Enum("open".into())),
    ];
    assert_eq!(
        shown(tree, 30, 1, &there).drawn(30, 1),
        "a C 42%  b open 42%\n"
    );
}

#[test]
fn a_skin_writes_a_value_in_its_own_way() {
    let of = |key: &'static str, value: MetricValue, format: &str| {
        drawn(
            &format!("value = metrics.{key}, format = '{format}'"),
            20,
            1,
            &[(key, value)],
        )
    };
    let used = || Percent(42.4);
    assert_eq!(of("context.used", used(), "{value}/{max}"), "42/100\n");
    assert_eq!(
        of("context.used", used(), "is {value} {unit}!"),
        "is 42 %!\n"
    );
    let tasks = Ratio {
        done: 3.0,
        total: 7.0,
    };
    assert_eq!(of("tasks.progress", tasks, "{value} of {max}"), "3 of 7\n");
    let skin = Skin::showing("text { value = 1, format = '{value + 1}' }");
    skin.frame(None);
    assert_eq!(
        skin.error(),
        "under: text: format: \"{value + 1}\" may hold {value}, {unit} and {max} and no other braces"
    );
}

#[test]
fn the_width_of_a_value_hangs_on_its_type() {
    let width = |props: &str, metric: Metric| {
        let tree = format!(
            "grid {{ row_defs = {{ 'auto' }}, text {{ value = metrics.{}, {props} }}, text {{ value = '|' }} }}",
            metric.0
        );
        let line = shown(&tree, 30, 1, &[metric]).drawn(30, 1);
        line.chars().position(|c| c == '|').unwrap()
    };
    for props in [
        "",
        "format = '{value}{unit} of {max}'",
        "trend = true",
        "icon = '漢'",
    ] {
        let of = |n| width(props, ("context.used", Percent(n)));
        assert_eq!(of(1.0), of(100.0), "{props}");
    }
}

#[test]
fn a_value_takes_its_short_form_before_it_is_cut() {
    let used = [("context.used", Percent(100.0))];
    assert_eq!(drawn("value = metrics.context.used", 3, 1, &used), "100\n");
    assert_eq!(drawn("value = metrics.context.used", 2, 1, &used), "1…\n");
    assert_eq!(
        drawn("value = metrics.context.used, icon = 'C'", 5, 1, &used),
        "C 100\n"
    );
}

#[test]
fn a_name_stands_for_another_text_and_a_number_for_a_colour() {
    let map = "value = metrics.git.pr, map = { open = '○', merged = '●' }";
    for (state, want) in [("open", "○\n"), ("merged", "●\n"), ("closed", "closed\n")] {
        assert_eq!(drawn(map, 9, 1, &[("git.pr", Enum(state.into()))]), want);
    }
    let tree = "text { value = metrics.context.used, color = '#090909',
        colors = { [90] = '#030303', [50] = '#020202', [10] = '#010101' } }";
    for (used, color) in [(5.0, 9), (10.0, 1), (89.0, 2), (90.0, 3)] {
        let line = shown(tree, 9, 1, &[("context.used", Percent(used))])
            .ansi(9, 1)
            .remove(0);
        assert!(
            line.contains(&format!("38;2;{color};{color};{color}m")),
            "{used}: {line:?}"
        );
    }
}

#[test]
fn an_arrow_shows_the_last_change() {
    let skin = Skin::new(
        "surfaces.under = function() return text { value = metrics.context.used, trend = true } end
        animate(function() wait(4) refresh() end)",
    );
    let on = |used| {
        skin.refresh(&[("context.used", Percent(used))]);
        skin.drawn(9, 1)
    };
    assert_eq!(on(41.0), "41%\n");
    assert_eq!(on(42.0), "42%▲\n");
    assert_eq!(on(42.0), "42%▲\n");
    assert_eq!(on(40.0), "40%▼\n");
    // Its room is there from the start.
    let tree = "grid { row_defs = { 'auto' }, text { value = metrics.context.used, trend = true },
        text { value = '|' } }";
    let wide = Skin::showing(tree);
    wide.refresh(&[("context.used", Percent(99.0))]);
    wide.refresh(&[("context.used", Percent(100.0))]);
    assert_eq!(wide.drawn(9, 1), "100%▲|\n");
    // It outlives a new tree.
    on(40.0);
    assert_eq!(on(40.0), "40%▼\n");
}

#[test]
fn a_new_text_of_the_same_length_wraps_anew() {
    let skin = Skin::showing(
        "grid { column_defs = { 6 }, text { value = metrics.model.name }, text { value = 'x' } }",
    );
    let on = |name: &str| {
        skin.refresh(&[("model.name", MetricValue::text(name))]);
        skin.drawn(6, 5)
    };
    assert_eq!(on("ab cd efg"), "ab cd\nefg\nx\n\n\n");
    assert_eq!(on("abcd efgh"), "abcd\nefgh\nx\n\n\n");
    assert_eq!(on("a bcdef gh"), "a\nbcdef\ngh\nx\n\n");
    assert_eq!(on("abcde f gh"), "abcde\nf gh\nx\n\n\n");
}

#[test]
fn a_text_stands_in_its_cell_as_it_is_aligned() {
    let used = [("context.used", Percent(7.0))];
    let of = |align: &str| {
        let props = format!("value = metrics.context.used, align = '{align}'");
        drawn(&props, 8, 1, &used)
    };
    assert_eq!(
        ["start", "center", "end"].map(of),
        ["7%\n", "   7%\n", "      7%\n"]
    );
}

#[test]
fn nothing_a_skin_writes_steers_the_terminal() {
    let tree =
        "text { icon = '\\27[1m', spans = { { value = 'a\\27[31mb' }, { value = '\\u{9b}31mc' },
        { value = metrics.model.name } } }";
    let name = [("model.name", MetricValue::text("x\u{1b}]0;y\u{7}"))];
    let line = shown(tree, 60, 1, &name).ansi(60, 1).remove(0);
    let escapes = line.matches('\u{1b}').count();
    assert_eq!(line.matches('\u{fffd}').count(), 5, "{line:?}");
    assert!(
        escapes <= 2 && !line.contains(['\u{9b}', '\u{7}']),
        "{line:?}"
    );
}

#[test]
fn a_link_goes_to_the_web_only() {
    for link in ["file:///x", "https://a b", "javascript:1"] {
        for props in [
            format!("link = '{link}'"),
            format!("spans = {{ {{ value = 'a', link = '{link}' }} }}"),
        ] {
            let skin = Skin::showing(&format!("text {{ {props} }}"));
            skin.frame(None);
            let error = skin.error();
            assert!(
                error.ends_with("is not an https: or http: address"),
                "{error}"
            );
        }
    }
    let url = |url: &str| MetricValue::Text {
        text: "main".into(),
        url: Some(url.into()),
    };
    let line = |address: &str| {
        let name = [("git.branch", url(address))];
        shown("text { value = metrics.git.branch }", 9, 1, &name)
            .ansi(9, 1)
            .remove(0)
    };
    assert!(line("https://example.com/b").contains("https://example.com/b"));
    assert!(!line("file:///b").contains("file:"));
}

#[test]
fn a_wide_glyph_is_never_cut_in_half() {
    for width in 0..9 {
        for height in 1..4 {
            for more in [
                "",
                "scroll = true, scroll_speed = 7",
                "ellipsis = 'left'",
                "ellipsis = 'middle'",
                "icon = '🚀'",
            ] {
                let tree = format!("text {{ value = '🚀a漢字 b🚀c', {more} }}");
                let skin = shown(&tree, width, height, &[]);
                for _ in 0..3 {
                    // Into more cells than it has: nothing may lie beyond its own.
                    let all = skin.drawn(width + 2, height + 1);
                    let widest = all.lines().map(gamebar_core::text::vlen).max().unwrap();
                    assert!(
                        widest <= width && all.lines().last() == Some(""),
                        "{width}x{height} {more}\n{all}"
                    );
                    skin.frame_on(&[(Surface::Under, width, height)], None);
                }
            }
        }
    }
}

#[test]
fn what_is_wrong_with_a_text_is_said() {
    for (props, message) in [
        (
            "value = 'a', spans = {}",
            "spans: a text has a value or spans, not both",
        ),
        (
            "spans = { { valeu = 1 } }",
            "spans: [1] valeu: there is no such property",
        ),
        (
            "spans = { 'a' }",
            "spans: \"a\" is not a table with a value",
        ),
        ("trend = 1", "trend: 1 is not true or false"),
        (
            "scroll_speed = 0",
            "scroll_speed: 0 is not a number from 0.1 to 100",
        ),
        (
            "fallback = metrics.git.pr",
            "fallback: it is a text or a number, not a metric",
        ),
        (
            "colors = { low = 'red' }",
            "colors: a table is not a table of colours by the value they start at",
        ),
        ("map = { open = 1 }", "map: 1 is not a text"),
    ] {
        let skin = Skin::showing(&format!("text {{ {props} }}"));
        skin.frame(None);
        assert_eq!(skin.error(), format!("under: text: {message}"));
    }
}

#[test]
fn every_type_is_written_by_itself() {
    for (key, value, want) in [
        ("session.cost", Money(12.34), "$12.34\n"),
        ("git.changed", Count(12_345.0), "12.3k\n"),
        ("session.duration", Duration(7500.0), "2h05m\n"),
    ] {
        assert_eq!(
            drawn(&format!("value = metrics.{key}"), 9, 1, &[(key, value)]),
            want
        );
    }
}

#[test]
fn an_arrow_is_of_the_metric_and_not_of_its_fallback() {
    let skin = Skin::showing("text { value = metrics.system.cpu, trend = true, fallback = 0 }");
    for cpu in [20.0, 70.0] {
        skin.refresh(&[("system.cpu", MetricValue::Percent(cpu))]);
    }
    assert!(skin.drawn(8, 1).contains('▲'));
    for _ in 0..2 {
        skin.refresh(&[]);
    }
    assert!(!skin.drawn(8, 1).contains('▲'), "{}", skin.drawn(8, 1));
    // A ratio rises like any number.
    let skin = Skin::showing("text { value = metrics.tasks.progress, trend = true }");
    for done in [1.0, 2.0] {
        skin.refresh(&[("tasks.progress", MetricValue::Ratio { done, total: 4.0 })]);
    }
    assert!(skin.drawn(8, 1).contains('▲'), "{}", skin.drawn(8, 1));
}

#[test]
fn moving_rows_show_the_last_one_without_a_pause_too() {
    let skin = Skin::showing(
        "text { value = 'one two three', ch_width = 5, scroll = true, scroll_pause = 0, scroll_speed = 5 }",
    );
    let seen = (0..4).any(|_| {
        skin.frame_on(&[(Surface::Under, 5, 2)], None);
        skin.drawn(5, 2).contains("three")
    });
    assert!(seen);
}
