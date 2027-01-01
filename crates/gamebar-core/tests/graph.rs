//! What a graph draws of a series, and how a history follows a metric.

mod common;

use common::{Skin, values};
use gamebar_core::glyph_sets::GlyphSets;
use gamebar_core::lua::Surface;
use gamebar_core::metrics::activity::activity_values;
use gamebar_core::metrics::registry::Registry;
use gamebar_core::metrics::value::MetricValue::{self, Counts, Percent, Ratio, Series};
use serde_json::json;

const CPU: &str = "system.cpu";

type Metric = (&'static str, MetricValue);

fn shown(tree: &str, width: usize, height: usize, metrics: &[Metric]) -> Skin {
    let skin = Skin::showing(tree);
    let sets = GlyphSets::named("half eighths box braille octant");
    skin.glyphs.set(sets.unwrap());
    skin.frame_on(&[(Surface::Under, width, height)], values(metrics));
    assert_eq!(skin.error(), "", "{tree}");
    skin
}

fn drawn(tree: &str, width: usize, height: usize) -> String {
    shown(tree, width, height, &[]).drawn(width, height)
}

/// Refreshes with the CPU at each of the values, a second apart.
fn feed(skin: &Skin, width: usize, height: usize, cpu: &[Option<f64>]) {
    for n in cpu {
        let of = n.map(|n| (CPU, Percent(n)));
        skin.frame_on(
            &[(Surface::Under, width, height)],
            values(&of.into_iter().collect::<Vec<_>>()),
        );
        assert_eq!(skin.error(), "");
    }
}

#[test]
fn a_line_has_four_dots_in_each_row() {
    let of = |n: f64| {
        let tree = format!("graph {{ mode = 'line', values = {{ {n} }}, max = 11 }}");
        drawn(&tree, 1, 3)
    };
    // One number is at the right, the newest place.
    assert_eq!(of(0.0), "\n\n⢀\n");
    assert_eq!(of(3.0), "\n\n⠈\n");
    assert_eq!(of(4.0), "\n⢀\n\n");
    assert_eq!(of(11.0), "⠈\n\n\n");
    let all: std::collections::BTreeSet<_> = (0..12).map(|n| of(f64::from(n))).collect();
    assert_eq!(all.len(), 12);
    // Steps are joined, a gap is not.
    let tree = "graph { mode = 'line', values = { 0, 3, 3, 0 }, max = 3 }";
    assert_eq!(drawn(tree, 2, 1), "⡸⢱\n");
}

#[test]
fn an_area_is_filled_from_the_bottom() {
    let of = |style: &str| {
        let tree = format!("graph {{ values = {{ 1, 2, 3, 4, 8 }}, max = 8 {style} }}");
        drawn(&tree, 5, 2)
    };
    assert_eq!(of(", style = 'block'"), "    █\n▂▄▆██\n");
    assert_eq!(of(""), "    ⢸\n  ⢀⣴⣿\n");
    assert_eq!(of(", style = 'octant'").lines().next(), Some("    ▐"));
}

#[test]
fn bars_have_a_width_a_room_between_and_a_colour_each() {
    let tree = "graph { mode = 'bars', values = { 1, 4, 8 }, bar_ch_width = 2, spacing = 1,
        colors = { [0] = '#010101', [4] = '#020202', [8] = '#030303' } }";
    let skin = shown(tree, 8, 1, &[]);
    assert_eq!(skin.drawn(8, 1), "▁▁ ▄▄ ██\n");
    let line = skin.ansi(8, 1).remove(0);
    let at = |color: &str| {
        line.find(color)
            .unwrap_or_else(|| panic!("{color} {line:?}"))
    };
    assert!(at("38;2;1;1;1m") < at("38;2;2;2;2m") && at("38;2;2;2;2m") < at("38;2;3;3;3m"));
    // Without the room for all of them neighbours are one bar.
    assert_eq!(skin.script.measured(Surface::Under).unwrap().ch_width, 8);
    let four = "graph { mode = 'bars', values = { 0, 8, 8, 8 } }";
    assert_eq!(drawn(four, 2, 1), "▄█\n");
    assert_eq!(drawn(tree, 1, 1), "\n");
}

#[test]
fn a_cell_takes_the_colour_of_its_higher_number() {
    for (values, color) in [("1, 9", 2), ("9, 1", 2), ("1, 1", 1)] {
        let tree = format!(
            "graph {{ values = {{ {values} }}, colors = {{ [0] = '#010101', [5] = '#020202' }} }}"
        );
        let line = shown(&tree, 1, 1, &[]).ansi(1, 1).remove(0);
        assert!(
            line.contains(&format!("38;2;{color};{color};{color}m")),
            "{line:?}"
        );
    }
}

#[test]
fn a_list_brings_its_own_range_and_width() {
    let cores = [("system.cores", Series(vec![0.0, 0.5, 1.0]))];
    let tree = "graph { mode = 'bars', values = metrics.system.cores }";
    let skin = shown(tree, 9, 1, &cores);
    assert_eq!(skin.drawn(9, 1), "▁▄█\n");
    assert_eq!(skin.script.measured(Surface::Under).unwrap().ch_width, 3);
    let work = [("git.work", Counts(vec![("changed", 1.0), ("ahead", 2.0)]))];
    let tree = "graph { mode = 'bars', values = metrics.git.work }";
    assert_eq!(shown(tree, 9, 1, &work).drawn(9, 1), "▄█\n");
    // Up to the largest when nothing says more, and with what is below zero.
    assert_eq!(
        drawn("graph { mode = 'bars', values = { 0, 0 } }", 9, 1),
        "▁▁\n"
    );
    let below = "graph { mode = 'bars', values = { -1, 0, 1 } }";
    assert_eq!(drawn(below, 9, 1), "▁▄█\n");
    let log = "graph { mode = 'bars', values = { 1, 10, 100 }, min = 1, scale = log }";
    assert_eq!(drawn(log, 9, 1), "▁▄█\n");
    // An absent or an empty one takes no room.
    let tree = "grid { row_defs = { 'auto' }, spacing = 1, graph { values = metrics.system.cores },
        graph { values = {} }, graph {}, text { value = '|' } }";
    assert_eq!(drawn(tree, 9, 1), "|\n");
}

#[test]
fn over_a_background_the_least_number_is_that_alone() {
    let of = |look: &str| {
        let tree = format!("graph {{ values = {{ 0, 4, 8 }}, max = 8, {look} }}");
        shown(&tree, 3, 1, &[])
    };
    let on = "background = '#010203'";
    let bars = of(&format!("mode = 'bars', {on}"));
    assert_eq!(bars.drawn(3, 1), " ▄█\n");
    assert!(bars.ansi(3, 1)[0].contains("48;2;1;2;3m"));
    assert_eq!(of("mode = 'bars'").drawn(3, 1), "▁▄█\n");
    // What is only little is seen.
    let little = format!("graph {{ mode = 'bars', values = {{ 0, 0.1, 8 }}, max = 8, {on} }}");
    assert_eq!(drawn(&little, 3, 1), " ▁█\n");
    // The same for an area, whose cells hold two numbers.
    let area = |look: &str| {
        let tree = format!("graph {{ values = {{ 0, 0, 0.1, 8 }}, max = 8, {look} }}");
        drawn(&tree, 2, 1)
    };
    assert_eq!(area(on), " ⣸\n");
    assert_eq!(area("style = 'braille'"), "⣀⣸\n");
    // A line stays one.
    let line = of(&format!("mode = 'line', {on}"));
    assert_eq!(line.drawn(3, 1), of("mode = 'line'").drawn(3, 1));
}

#[test]
fn bars_and_an_area_are_filled_from_the_base() {
    let of = |look: &str, height: usize| {
        let tree = format!("graph {{ values = {{ 2, 4, -4, -2 }}, base = 0, {look} }}");
        drawn(&tree, 4, height)
    };
    // The range goes as far as the numbers do, and the base lies in the middle of it.
    assert_eq!(of("mode = 'bars'", 2), "▄█\n  ██\n");
    assert_eq!(of("mode = 'area', style = 'braille'", 2), "  ⣼\n   ⡟\n");
    let ground = "mode = 'bars', color = '#040506', background = '#010203'";
    // Over a known ground the part that hangs from above is as exact as the one that stands.
    let on = of(ground, 2);
    assert_eq!(on, "▄█\n  █▄\n");
    // A base within a cell: half of it up and half of it down.
    let on = of(ground, 1);
    assert_eq!(on, "─▄▄─\n");
}

#[test]
fn a_base_widens_the_range_and_is_none_of_a_line() {
    // Above the base alone: the same as from the bottom.
    let of = |look: &str| drawn(&format!("graph {{ mode = 'bars', {look} }}"), 3, 1);
    assert_eq!(
        of("values = { 1, 4, 8 }, base = 0"),
        of("values = { 1, 4, 8 }")
    );
    // All of them below it.
    let tree = "graph { mode = 'bars', values = { 4, 8 }, min = 0, base = 8 }";
    assert_eq!(drawn(tree, 2, 2), "█\n\n");
    let further = "graph { mode = 'bars', values = { 4, 8 }, base = 16 }";
    assert_eq!(drawn(further, 2, 2), "██\n█\n");
    let skin = Skin::showing("graph { mode = 'line', values = { 1 }, base = 0 }");
    skin.frame_on(&[(Surface::Under, 3, 1)], values(&[]));
    assert!(
        skin.error().contains("base: a line is not filled"),
        "{}",
        skin.error()
    );
}

#[test]
fn a_cell_takes_the_colour_of_the_number_further_from_the_base() {
    for (values, color) in [("1, -9", 1), ("-9, 1", 1), ("9, -1", 2)] {
        let tree = format!(
            "graph {{ values = {{ {values} }}, base = 0, min = -9, max = 9,
                colors = {{ [-9] = '#010101', [0] = '#020202' }} }}"
        );
        let line = shown(&tree, 1, 1, &[]).ansi(1, 1).remove(0);
        assert!(
            line.contains(&format!("38;2;{color};{color};{color}m")),
            "{line:?}"
        );
    }
}

#[test]
fn a_history_moves_with_the_time() {
    let tree = "graph { mode = 'bars', values = history(metrics.system.cpu, 4), ch_width = 4 }";
    let skin = Skin::showing(tree);
    feed(&skin, 4, 1, &[Some(50.0)]);
    assert_eq!(skin.drawn(4, 1), "   ▄\n");
    let calls = skin.script.counts().calls;
    feed(&skin, 4, 1, &[Some(100.0), Some(0.0)]);
    assert_eq!(skin.drawn(4, 1), " ▄█▁\n");
    assert_eq!(skin.script.counts().calls, calls);
    // An absent value is a gap and not a zero. The graph is built again and goes on.
    feed(&skin, 4, 1, &[None, None, Some(100.0)]);
    assert_eq!(skin.drawn(4, 1), "▁  █\n");
    assert!(skin.script.counts().calls > calls);
    let filled = "graph { mode = 'bars', values = history(metrics.system.cpu, 4), fallback = 50 }";
    assert_eq!(drawn(filled, 4, 1), "▄▄▄▄\n");
}

#[test]
fn a_history_is_a_value_too() {
    let tree = "grid { column_defs = { 4 }, row_defs = { 1, 1, 1 },
        bar { value = history(metrics.system.cpu, 60) },
        text { value = history(metrics.system.cpu, 60, 'max') },
        text { value = history(metrics.tasks.progress, 60, 'last'), fallback = 'none' } }";
    let skin = Skin::showing(tree);
    feed(&skin, 4, 3, &[None]);
    assert_eq!(skin.drawn(4, 3), "\n\nnone\n");
    feed(&skin, 4, 3, &[Some(20.0), Some(80.0)]);
    assert_eq!(skin.drawn(4, 3), "██\n80%\nnone\n");
    let ratio = (
        "tasks.progress",
        Ratio {
            done: 1.0,
            total: 4.0,
        },
    );
    skin.frame_on(&[(Surface::Under, 4, 3)], values(&[ratio]));
    assert_eq!(skin.drawn(4, 3), "██\n80%\n25%\n");
}

#[test]
fn trees_share_a_history_of_the_longest_span() {
    let skin = Skin::new(
        "local long = true
        surfaces.under = function()
            return graph { mode = 'bars', values = history(metrics.system.cpu, 2) }
        end
        surfaces.above = function()
            return if long then graph { values = history(metrics.system.cpu, 5) } else nil
        end
        animate(function() wait(6) long = false refresh('above') end)",
    );
    let on = |count: usize| {
        for _ in 0..count {
            let both = [(Surface::Under, 4, 1), (Surface::Above, 4, 1)];
            skin.frame_on(&both, values(&[(CPU, Percent(1.0))]));
            assert_eq!(skin.error(), "");
        }
        skin.script.kept(CPU)
    };
    assert_eq!(on(1), [5]);
    assert_eq!(on(4), [5]);
    assert_eq!(on(4), [2]);
}

#[test]
fn a_history_lives_as_long_as_it_is_shown() {
    let skin = Skin::new(
        "local h = history(metrics.system.cpu, 10)
        local g = graph { mode = 'bars', values = h, ch_width = 3 }
        local is_shown = true
        surfaces.under = function() return if is_shown then g else nil end
        animate(function()
            wait(3) refresh()
            wait(2) is_shown = false refresh()
            wait(3) is_shown = true refresh()
        end)",
    );
    let mut seen = Vec::new();
    for _ in 0..10 {
        feed(&skin, 3, 1, &[Some(100.0)]);
        let known = skin.script.kept(CPU).len();
        seen.push((known, skin.drawn(3, 1).trim().chars().count()));
    }
    // Building again leaves it as it is. It ends with the refresh that nothing asked for it in.
    assert_eq!(seen[4].0, 1);
    let gone = seen.iter().position(|(known, _)| *known == 0).unwrap();
    assert!(
        gone > 4 && seen[gone..gone + 3].iter().all(|s| s.0 == 0),
        "{seen:?}"
    );
    assert_eq!(seen.last(), Some(&(1, 1)), "{seen:?}");
}

#[test]
fn a_metric_is_demanded_for_its_history() {
    let skin = Skin::showing("graph { values = history(metrics.system.cpu, 60) }");
    let mut registry = Registry::new();
    skin.frame(None);
    skin.script.demand(&mut registry);
    assert!(registry.every(CPU).is_some());
}

#[test]
fn the_tool_calls_have_their_shape() {
    let starts = [1.2, 1.5, 1.9, 9.1, 9.3, 14.5, 21.0, 21.1, 21.2, 21.3, 27.9];
    let st = json!({ "calls": starts });
    let tree = "graph { mode = 'bars', values = history(metrics.activity.tools, 28, 'sum') }";
    let skin = Skin::showing(tree);
    // The first frame is at the second 1.
    for now in 1..28 {
        let all = activity_values(&st, f64::from(now), |_| Ok(None)).unwrap();
        let tools = ("activity.tools", all["activity.tools"].clone());
        skin.frame_on(&[(Surface::Under, 14, 1)], values(&[tools]));
    }
    // Two seconds a bar; a call counts in the second that it started before the end of. So there
    // are 3 in the bar of the seconds 2 and 3, 2 in that of 10, 1 in 15, 1 in 21 and 3 in 22.
    assert_eq!(skin.drawn(14, 1), "▁█▁▁▁▅▁▃▁▁▃█▁▁\n");
}

#[test]
fn nothing_is_drawn_beside_a_graph() {
    for tree in [
        "graph { mode = 'bars', values = { 1, 2, 3 }, bar_ch_width = 2, spacing = 1 }",
        "graph { mode = 'bars', style = 'octant', values = { 1, 2, 3 } }",
        "graph { mode = 'line', values = { 5, 2, 3, 1, 4, 0, 7 } }",
        "graph { values = history(metrics.system.cpu, 3) }",
    ] {
        for width in 0..7 {
            for height in 0..4 {
                let more = shown(tree, width, height, &[(CPU, Percent(70.0))]);
                let more = more.drawn(width + 2, height + 1);
                let widest = more.lines().map(gamebar_core::text::vlen).max().unwrap();
                assert!(widest <= width, "{tree} {width}x{height}\n{more}");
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
fn what_is_wrong_with_a_graph_is_said() {
    for (tree, message) in [
        (
            "graph { mode = 'line', style = 'block' }",
            "graph: style: a line has the style braille or octant",
        ),
        (
            "graph { mode = 'dots' }",
            "graph: mode: \"dots\" is not one of bars, area, line",
        ),
        (
            "graph { values = metrics.system.cpu }",
            "graph: values: system.cpu is not a list of numbers",
        ),
        (
            "graph { values = { 'x' } }",
            "graph: values: \"x\" is not a number",
        ),
        (
            "graph { values = 5 }",
            "graph: values: 5 is not a list of numbers, a metric that is one or a history",
        ),
        (
            "graph { values = { 1 }, scale = log }",
            "graph: min: the scale log needs one above 0",
        ),
        (
            "graph { values = { 1 }, low = 1 }",
            "graph: there is no property \"low\"",
        ),
        (
            "bar { value = history(metrics.activity.tools, 9) }",
            "bar: max: activity.tools has no end of its own, so say one",
        ),
    ] {
        let skin = Skin::showing(tree);
        skin.frame(None);
        assert_eq!(skin.error(), format!("under: {message}"));
    }
    for (call, message) in [
        (
            "metrics.system.cpu, 21601",
            "a history has a whole number of seconds from 1 to 21600",
        ),
        (
            "metrics.system.cpu, 0",
            "a history has a whole number of seconds from 1 to 21600",
        ),
        (
            "metrics.system.cpu, 1.5",
            "a history has a whole number of seconds from 1 to 21600",
        ),
        (
            "metrics.system.cpu",
            "a history has a whole number of seconds from 1 to 21600",
        ),
        ("metrics.git.branch, 9", "git.branch is not a number"),
        ("metrics.system.cores, 9", "system.cores is not a number"),
        ("5, 9", "a history is one of a metric"),
        (
            "metrics.system.cpu, 9, 'min'",
            "a history is a sum, avg, max or last, not \"min\"",
        ),
    ] {
        let skin = Skin::showing(&format!("graph {{ values = history({call}) }}"));
        skin.frame(None);
        assert_eq!(skin.error(), format!("skin.luau:1: {message}"));
    }
}

#[test]
fn a_fallback_fills_gaps_and_not_the_room_before_a_short_list() {
    let tree = "graph { values = { 4, 8 }, max = 8, style = 'block', ch_width = 6, fallback = 8 }";
    assert_eq!(drawn(tree, 6, 1), "    ▄█\n");
}

#[test]
fn an_absent_series_is_drawn_as_its_fallback() {
    let tree =
        "graph { values = metrics.system.cores, style = 'block', ch_width = 3, fallback = 1 }";
    assert_eq!(drawn(tree, 3, 1), "███\n");
}

#[test]
fn a_history_outlives_a_surface_that_fails_for_a_while() {
    let skin = Skin::new(
        "surfaces.under = function()
            if metrics.git.branch.value == 'bad' then error('no') end
            return graph { mode = 'bars', values = history(metrics.system.cpu, 20), ch_width = 20 }
        end",
    );
    skin.glyphs.set(GlyphSets::named("eighths").unwrap());
    for second in 0..20 {
        let branch = if second == 5 { "bad" } else { "good" };
        skin.refresh(&[
            (CPU, Percent(100.0)),
            ("git.branch", MetricValue::text(branch)),
        ]);
        assert_eq!(
            skin.error().is_empty(),
            !(5..15).contains(&second),
            "{second}"
        );
    }
    assert_eq!(skin.drawn(20, 1), "█".repeat(20) + "\n");
}
