//! What a bar and a meter draw for a value or a piece of their range.

mod common;

use common::{Skin, values};
use gamebar_core::lua::{Change, Surface};
use gamebar_core::metrics::value::MetricValue::{self, Count, Percent, Ratio};

type Metric = (&'static str, MetricValue);

fn shown(tree: &str, width: usize, height: usize, metrics: &[Metric]) -> Skin {
    let skin = Skin::showing(tree);
    skin.frame_on(&[(Surface::Under, width, height)], values(metrics));
    assert_eq!(skin.error(), "", "{tree}");
    skin
}

fn drawn(tree: &str, width: usize, height: usize) -> String {
    shown(tree, width, height, &[]).drawn(width, height)
}

fn error(tree: &str) -> String {
    let skin = Skin::showing(tree);
    skin.frame(None);
    skin.error()
}

#[test]
fn a_bar_fills_its_cells_by_eighths() {
    assert_eq!(drawn("bar { value = 37 }", 10, 1), "███▊\n");
    assert_eq!(drawn("bar { value = 3, max = 4 }", 2, 2), "█▌\n█▌\n");
    assert_eq!(drawn("bar { value = 0 }", 10, 1), "\n");
    assert_eq!(drawn("bar { value = 100 }", 3, 1), "███\n");
    let up = "bar { value = 40, direction = 'up' }";
    assert_eq!(drawn(up, 1, 3), "\n▂\n█\n");
    // What is left, from the other end; without a colour beneath in whole cells.
    assert_eq!(
        drawn("bar { value = 50, direction = 'right' }", 4, 1),
        "  ██\n"
    );
    assert_eq!(
        drawn("bar { value = 50, direction = 'down' }", 1, 2),
        "█\n\n"
    );
}

#[test]
fn a_piece_is_drawn_from_low_to_high() {
    let of = |low: f64, high: f64| {
        drawn(
            &format!("bar {{ low = {low}, high = {high}, max = 10 }}"),
            10,
            1,
        )
    };
    assert_eq!(of(2.0, 6.5), "  ████▌\n");
    assert_eq!(of(6.5, 2.0), "  ████▌\n");
    assert_eq!(drawn("bar { low = 5, max = 10 }", 10, 1), "     █████\n");
    // Shorter than a cell and in the middle of one: a needle, thin or thick.
    assert_eq!(of(3.3, 3.5), "   │\n");
    assert_eq!(of(3.2, 3.8), "   ┃\n");
    assert_eq!(of(3.5, 3.5), "   │\n");
    assert_eq!(of(10.0, 10.0), "         │\n");
    let up = "bar { low = 1.5, high = 1.5, max = 3, direction = 'up' }";
    assert_eq!(drawn(up, 1, 3), "\n─\n\n");
}

#[test]
fn a_right_edge_is_exact_over_a_known_colour() {
    let of = |props: &str, low: f64| {
        let tree = format!("bar {{ low = {low}, max = 4, color = '#0a0b0c' {props} }}");
        shown(&tree, 4, 1, &[]).ansi(4, 1).remove(0)
    };
    let line = of(", track = '#010203'", 1.25);
    // The empty left quarter in the colour of the track, on the colour of the bar.
    let (before, _) = line.split_once('▎').expect(&line);
    let last = before.rsplit('▏').next().unwrap();
    assert!(
        last.contains("38;2;1;2;3") && last.contains("48;2;10;11;12"),
        "{line:?}"
    );
    assert!(of("", 1.25).contains(" ") && !of("", 1.25).contains('▎'));
    let plain = |low| gamebar_core::text::strip_ansi(&of("", low));
    assert_eq!([plain(1.25), plain(1.75)], [" ███", "  ██"]);
    let up = "bar { low = 1.25, max = 2, direction = 'up', color = '#0a0b0c', track = '#010203' }";
    assert_eq!(drawn(up, 1, 2), "▂\n\n");
}

#[test]
fn a_bar_takes_its_colours_from_its_value_or_its_place() {
    let line = |props: &str, used: f64| {
        let tree = format!("bar {{ value = metrics.context.used, {props} }}");
        let skin = shown(&tree, 3, 1, &[("context.used", Percent(used))]);
        skin.ansi(3, 1).remove(0)
    };
    let steps = "color = '#030303', colors = { [50] = '#010101', [90] = '#020202' }";
    for (used, color) in [(49.0, 3), (50.0, 1), (95.0, 2)] {
        let line = line(steps, used);
        assert!(
            line.contains(&format!("38;2;{color};{color};{color}m")),
            "{used} {line:?}"
        );
    }
    let line = line("color = { '#ff0000', '#0000ff' }", 67.0);
    let at = |color: &str| {
        line.find(color)
            .unwrap_or_else(|| panic!("{color}: {line:?}"))
    };
    assert!(at("38;2;255;0;0") < at("38;2;128;0;128"), "{line:?}");
    assert!(
        !line.contains("38;2;0;0;255"),
        "the gradient is that of the whole bar"
    );
}

#[test]
fn a_value_outside_the_range_is_at_its_end() {
    assert_eq!(drawn("bar { value = 500 }", 3, 1), "███\n");
    assert_eq!(drawn("bar { value = -5, min = -1, max = 1 }", 3, 1), "\n");
    assert_eq!(drawn("bar { value = 0, min = -1, max = 1 }", 4, 1), "██\n");
}

#[test]
fn a_scale_divides_the_range() {
    assert_eq!(
        drawn("bar { value = 10, min = 1, scale = log }", 4, 1),
        "██\n"
    );
    assert_eq!(drawn("bar { value = 50, scale = linear }", 4, 1), "██\n");
    let square = "bar { value = 50, scale = function(x) return x * x end }";
    assert_eq!(drawn(square, 4, 1), "█\n");
    let beyond = "bar { value = 50, scale = function(x) return 4 * x end }";
    assert_eq!(drawn(beyond, 4, 1), "████\n");
    // The library's body, for one who copies it, is the scale from 1 to 100.
    let copy = "bar { value = 10, min = 1, scale = function(x) return log(x) end }";
    assert_eq!(drawn(copy, 4, 1), "██\n");
}

#[test]
fn a_scale_of_the_skin_is_sampled_once() {
    let skin = Skin::new(
        "count = 0
        local function curve(x) count += 1 return x end
        local b = bar { value = metrics.context.used, scale = curve }
        local t = text { value = '' }
        surfaces.under = function() return grid { b, function() return
            bar { value = 50, scale = curve } end, t, column_defs = { 4 }, row_defs = { 1, 1, 1 } } end
        animate(function() wait(2) b.track = 'red' wait(1) refresh() wait(1) t.value = tostring(count) end)",
    );
    for used in [25.0, 50.0, 50.0, 50.0, 75.0, 75.0] {
        skin.refresh(&[("context.used", Percent(used))]);
        assert_eq!(skin.error(), "");
    }
    assert_eq!(skin.drawn(4, 3), "███\n██\n1024\n");
}

#[test]
fn a_scale_that_fails_takes_its_surface_with_it() {
    for (body, message) in [
        ("return 'x'", "a scale returns a number, not a string"),
        ("return 0/0", "a scale returns a number, not nan"),
        ("error('no', 0)", "no"),
        ("while true do end", "skin.luau:1: ran past its 50 ms"),
    ] {
        let skin = Skin::showing(&format!(
            "bar {{ value = 1, scale = function(x) {body} end }}"
        ));
        skin.frame(None);
        let error = skin.error();
        // The frame may have less left than the scale.
        let is_late = message.contains("ran past") && error.contains("ran past the frame's 30 ms");
        assert!(error == message || is_late, "{error}");
        assert_eq!(skin.drawn(3, 1), "\n");
    }
}

#[test]
fn a_fallback_stands_for_an_absent_value() {
    let of = |props: &str| {
        let tree = format!(
            "grid {{ row_defs = {{ 'auto' }}, spacing = 1, bar {{ ch_width = 4, value = metrics.context.used {props} }},
            text {{ value = '|' }} }}"
        );
        drawn(&tree, 10, 1)
    };
    assert_eq!(of(", fallback = 50"), "██   |\n");
    assert_eq!(of(", fallback = 0"), "     |\n");
    assert_eq!(of(""), "     |\n");
    // Of itself an absent one takes no room.
    let tree = "grid { row_defs = { 'auto' }, spacing = 1, bar { value = metrics.context.used },
        meter { value = metrics.context.used }, text { value = '|' } }";
    assert_eq!(drawn(tree, 10, 1), "|\n");
}

#[test]
fn a_meter_has_whole_and_half_glyphs() {
    let glyphs = "glyphs = { full = 'O', half = 'c', empty = '.' }";
    let of = |props: &str, width| drawn(&format!("meter {{ {glyphs}, {props} }}"), width, 1);
    assert_eq!(
        of("value = 3.5, max = 5, count = 5, spacing = 1", 20),
        "O O O c .\n"
    );
    assert_eq!(of("value = 3.4, max = 5, count = 5", 20), "OOOc.\n");
    assert_eq!(
        of("value = 3.5, max = 5, count = 5, direction = 'right'", 20),
        "...cO\n"
    );
    assert_eq!(of("low = 1, high = 3, max = 5, count = 5", 20), ".OO..\n");
    assert_eq!(of("low = 3, high = 3, max = 5, count = 5", 20), "...O.\n");
    // The room between them goes first, then what does not fit.
    assert_eq!(
        of("value = 3.5, max = 5, count = 5, spacing = 2", 9),
        "O O O c .\n"
    );
    assert_eq!(
        of("value = 3.5, max = 5, count = 5, spacing = 1", 8),
        "OOOc.\n"
    );
    assert_eq!(
        of("value = 3.5, max = 5, count = 5, spacing = 1", 3),
        "OOO\n"
    );
    assert_eq!(drawn("meter { value = 34, count = 3 }", 9, 1), "■□□\n");
    let hearts = "meter { value = 50, count = 2, glyphs = { full = '❤️', empty = '🖤' } }";
    assert_eq!(drawn(hearts, 9, 1), "❤️🖤\n");
    assert_eq!(drawn(hearts, 3, 1), "❤️\n");
    let up = "meter { value = 50, count = 2, direction = 'up', spacing = 1 }";
    assert_eq!(drawn(up, 3, 3), "□\n\n■\n");
}

#[test]
fn a_size_follows_the_glyphs() {
    for (tree, want) in [
        ("bar { value = 1 }", (10, 1, 1, 1)),
        ("bar { value = 1, direction = 'up' }", (1, 1, 4, 1)),
        ("meter { value = 1, count = 5, spacing = 1 }", (9, 5, 1, 1)),
        (
            "meter { value = 1, count = 5, glyphs = { full = '🖤' } }",
            (10, 10, 1, 1),
        ),
        (
            "meter { value = 1, count = 3, spacing = 1, direction = 'down' }",
            (1, 1, 5, 3),
        ),
    ] {
        let skin = shown(tree, 80, 5, &[]);
        let m = skin.script.measured(Surface::Under).unwrap();
        let got = (m.ch_width, m.min_ch_width, m.ch_height, m.min_ch_height);
        assert_eq!(got, want, "{tree}");
    }
}

#[test]
fn a_ratio_has_an_end_and_a_count_needs_one() {
    let tasks = Ratio {
        done: 1.0,
        total: 4.0,
    };
    let tree = "bar { value = metrics.tasks.progress }";
    assert_eq!(
        shown(tree, 4, 1, &[("tasks.progress", tasks)]).drawn(4, 1),
        "█\n"
    );
    let none = Ratio {
        done: 0.0,
        total: 0.0,
    };
    assert_eq!(
        shown(tree, 4, 1, &[("tasks.progress", none)]).drawn(4, 1),
        "\n"
    );
    let tree = "bar { value = metrics.git.changed, max = metrics.git.added }";
    let both = [("git.changed", Count(1.0)), ("git.added", Count(2.0))];
    assert_eq!(shown(tree, 4, 1, &both).drawn(4, 1), "██\n");
    assert_eq!(
        error("bar { value = metrics.git.changed }"),
        "under: bar: max: git.changed has no end of its own, so say one"
    );
}

#[test]
fn a_new_value_is_drawn_without_a_layout() {
    let skin = Skin::showing("bar { value = metrics.context.used, ch_width = 4 }");
    let on = |used| {
        (
            skin.refresh(&[("context.used", Percent(used))]),
            skin.drawn(4, 1),
        )
    };
    on(25.0);
    let calls = skin.script.counts().calls;
    assert_eq!(on(75.0), (Change::Look, "███\n".into()));
    assert_eq!(skin.script.counts().calls, calls);
}

#[test]
fn nothing_is_drawn_beside_a_bar() {
    let trees = [
        "bar { low = 20, high = 63, track = 'blue', color = 'red' }",
        "bar { value = 63, direction = 'up' }",
        "meter { value = 50, count = 4, spacing = 1, glyphs = { full = '🖤', empty = '.' } }",
        "meter { value = 50, count = 4, spacing = 1, direction = 'down', glyphs = { full = '🖤' } }",
    ];
    for tree in trees {
        for width in 0..7 {
            for height in 0..5 {
                let more = shown(tree, width, height, &[]).drawn(width + 2, height + 1);
                let widest = more.lines().map(gamebar_core::text::vlen).max().unwrap();
                assert!(
                    widest <= width && more.ends_with("\n"),
                    "{tree} {width}x{height}\n{more}"
                );
                assert_eq!(
                    more.lines().last(),
                    Some(""),
                    "{tree} {width}x{height}\n{more}"
                );
            }
        }
    }
}

#[test]
fn what_is_wrong_with_a_bar_is_said() {
    for (tree, message) in [
        (
            "bar { value = 1, scale = log }",
            "bar: min: the scale log needs one above 0",
        ),
        (
            "bar { value = 1, min = 5, max = 5 }",
            "bar: max: it is not above min",
        ),
        (
            "bar { value = 1, low = 1 }",
            "bar: value: it has a value, or low and high, not both",
        ),
        (
            "bar { value = 'x' }",
            "bar: value: \"x\" is not a number or a metric that is one",
        ),
        (
            "bar { value = metrics.git.pr }",
            "bar: value: git.pr is not a number",
        ),
        (
            "bar { direction = 'north' }",
            "bar: direction: \"north\" is not one of left, right, up, down",
        ),
        (
            "bar { glyphs = {} }",
            "bar: there is no property \"glyphs\"",
        ),
        (
            "meter { count = 0 }",
            "meter: count: 0 is not a number from 1 to 1000",
        ),
        (
            "meter { glyphs = { whole = 'x' } }",
            "meter: glyphs: a table is not a table with the texts full, half and empty",
        ),
        (
            "text { color = { 'red' } }",
            "text: color: a table is not a colour",
        ),
    ] {
        assert_eq!(error(tree), format!("under: {message}"));
    }
}
