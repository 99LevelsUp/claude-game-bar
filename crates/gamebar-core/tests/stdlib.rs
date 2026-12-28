//! The standard library of skins, and what is drawn with other glyph sets.

mod common;

use common::{Skin, values};
use gamebar_core::glyph_sets::GlyphSets;
use gamebar_core::lua::Surface;
use gamebar_core::metrics::value::MetricValue::{Count, Percent};
use gamebar_core::metrics::value::{Item, MetricValue};

const LIBRARY: &str = include_str!("../../../skin-lib/stdlib.luau");
const SAMPLE: &str = include_str!("fixtures/skins/sample/skin.luau");

/// What the first frame of `skin` draws, its lines joined with `|`.
fn show(skin: &Skin, width: usize, height: usize) -> String {
    skin.frame_on(&[(Surface::Under, width, height)], values(&[]));
    assert_eq!(skin.error(), "");
    let drawn = skin.drawn(width, height);
    drawn.trim_end_matches('\n').replace('\n', "|")
}

fn drawn(tree: &str, width: usize, height: usize) -> String {
    show(&Skin::showing(tree), width, height)
}

fn error(tree: &str) -> String {
    let skin = Skin::showing(tree);
    skin.refresh(&[]);
    skin.error()
}

fn sets(names: &str) -> GlyphSets {
    GlyphSets::named(names).unwrap()
}

#[test]
fn children_lie_beside_below_and_over_each_other() {
    let two = "{ text { value = 'ab' }, text { value = 'c' } }";
    assert_eq!(drawn(&format!("row {two}"), 9, 3), "abc");
    assert_eq!(drawn(&format!("column {two}"), 9, 3), "ab|c");
    assert_eq!(
        drawn(&format!("box {two}"), 6, 4),
        "┌────┐|│ab  │|│c   │|└────┘"
    );
    assert_eq!(drawn(&format!("stack {two}"), 9, 3), "cb");
    let grown =
        "row { text { value = 'a' }, text { value = ' ', grow = 1 }, text { value = 'b' } }";
    assert_eq!(drawn(grown, 6, 1), "a    b");
    // Each says itself where it is in the cell.
    let corner =
        "stack { text { value = 'a' }, text { value = 'b', align = 'end', valign = 'end' } }";
    assert_eq!(drawn(corner, 4, 2), "a|   b");
    let own = "box { border = 'double', header = 'T', text { value = 'x' } }";
    assert_eq!(drawn(own, 7, 3), "╔═ T ═╗|║x    ║|╚═════╝");
}

#[test]
fn the_centre_of_an_anchor_is_in_the_middle() {
    let tree = "anchor { left = text { value = 'a long text' }, center = text { value = 'mid' },
        right = text { value = 'r' } }";
    for (width, middle) in [(61, 29), (120, 58)] {
        let line = drawn(tree, width, 1);
        assert!(line.starts_with("a long text "), "{line}");
        assert_eq!(
            line.find("mid").map(|at| at.abs_diff(middle) <= 1),
            Some(true)
        );
        assert_eq!(line.find('r'), Some(width - 1));
    }
    assert_eq!(drawn(tree, 61, 1).find("mid"), Some(29), "exactly");
    // A side that is not there keeps its room.
    assert_eq!(
        drawn("anchor { center = text { value = 'x' } }", 5, 1),
        "  x"
    );
    assert_eq!(
        drawn("anchor { right = text { value = 'x' } }", 5, 1),
        "    x"
    );
    let filled = "anchor { left = function(s) return text { value = s.ch_width } end }";
    assert_eq!(drawn(filled, 40, 1), "20");
}

#[test]
fn series_have_two_presets() {
    let values = "{ values = { 1, 2, 4, 8 }, max = 8 }";
    assert_eq!(drawn(&format!("sparkline {values}"), 2, 1), "⣀⣼");
    assert_eq!(drawn(&format!("columns {values}"), 4, 1), "▁▂▄█");
}

#[test]
fn a_message_names_the_component() {
    let of = |tree| error(tree).replace("under: ", "");
    assert_eq!(
        of("box { heder = 'x' }"),
        "box: there is no property \"heder\""
    );
    assert_eq!(
        of("row { text { value = 'a' }, box { 5 } }"),
        "row[2] box[1] a number is not an element"
    );
    assert_eq!(
        of("column { name = 'usage', border = 1 }"),
        "usage: border: 1 is not a line style or a table of 8 characters one cell wide"
    );
    assert_eq!(of("grid { name = 5 }"), "grid: name: 5 is not a text");
    let skin = Skin::new(
        "local title = styled(text, { color = 'red' })
        surfaces.under = function() return box 'x' end
        surfaces.above = function() return anchor { text { value = 'x' } } end
        surfaces.pane = function() return title 'x' end
        surfaces.underlay = function() return styled(text) end",
    );
    let all = Surface::ALL.map(|s| (s, 9, 1));
    skin.frame_on(&all, None);
    let errors = Surface::ALL.map(|s| skin.script.error(s).unwrap().message);
    assert_eq!(
        errors,
        [
            "skin.luau:2: box takes one table",
            "skin.luau:3: anchor takes left, center and right, not children",
            "skin.luau:4: a component takes one table",
            "skin.luau:5: styled takes a component and a table of its defaults",
        ]
    );
}

#[test]
fn a_failed_cell_names_the_component() {
    let skin = Skin::new(
        "local other = text { value = 'a' }
        surfaces.under = function()
            return box { other, function() other.value = 'b' return text {} end, row_defs = { '*', '*' } }
        end",
    );
    skin.refresh(&[]);
    assert_eq!(
        skin.error(),
        "under: box[2]: the function changed an element other than the one it returned"
    );
}

#[test]
fn a_styled_component_has_defaults() {
    let skin = Skin::new(
        "local red = styled(text, { color = '#010101', value = 'x', align = 'end' })
        local shown = styled(red, { value = 'y' })
        surfaces.under = function()
            return column { red {}, red { color = '#020202', value = 'z' }, shown { align = 'start' } }
        end",
    );
    assert_eq!(show(&skin, 3, 3), "  x|  z|y");
    let lines = skin.ansi(3, 3);
    assert!(lines[0].contains("38;2;1;1;1") && lines[2].contains("38;2;1;1;1"));
    assert!(lines[1].contains("38;2;2;2;2") && !lines[1].contains("38;2;1;1;1"));
}

#[test]
fn a_responsive_function_picks_by_the_width() {
    let skin = Skin::new(
        "local function named(name) return function(s) return text { value = name .. s.ch_width } end end
        surfaces.under = responsive { [80] = named 's', [0] = named 'n', [140] = named 'w' }
        surfaces.above = responsive { [80] = named 's', [140] = named 'w' }",
    );
    for (width, want) in [
        (0, ""),
        (2, "n2"),
        (79, "n79"),
        (80, "s80"),
        (139, "s139"),
        (140, "w140"),
    ] {
        assert_eq!(show(&skin, width, 1), want);
    }
    skin.frame_on(&[(Surface::Above, 20, 1)], None);
    let tree = skin.script.outline(Surface::Above).unwrap();
    assert!(tree.contains("s20"), "{tree}");
    for wrong in ["{}", "{ [0] = 1 }", "{ wide = tostring }", "5"] {
        let wrong = error(&format!("responsive({wrong})"));
        assert!(
            wrong.starts_with("skin.luau:1: responsive takes "),
            "{wrong}"
        );
    }
}

#[test]
fn a_skin_may_copy_the_library() {
    let skin = Skin::new(&format!(
        "local lib = (function() {LIBRARY} end)()
        surfaces.under = function()
            return lib.box {{ lib.anchor {{ left = text {{ value = 'a' }}, right = text {{ value = 'b' }} }} }}
        end"
    ));
    assert_eq!(show(&skin, 6, 3), "┌────┐|│a  b│|└────┘");
}

#[test]
fn a_function_is_told_the_glyph_sets() {
    let skin = Skin::showing(
        "grid { function(cell)
            local names = {}
            for name in cell.glyphs do table.insert(names, name) end
            table.sort(names)
            return text { value = table.concat(names, ' ') }
        end, column_defs = { '*' }, row_defs = { '*' } }",
    );
    skin.glyphs.set(sets("half eighths"));
    assert_eq!(show(&skin, 60, 1), "eighths half");
    skin.glyphs.set(sets("braille"));
    // Other sets build the surface again.
    assert_eq!(show(&skin, 60, 1), "braille");
}

#[test]
fn what_a_terminal_lacks_is_drawn_plainer() {
    let with = |names, tree: &str, width, height| {
        let skin = Skin::showing(tree);
        skin.glyphs.set(sets(names));
        show(&skin, width, height)
    };
    let area = "graph { style = 'octant', values = { 1, 2, 3, 4 }, max = 4 }";
    assert_eq!(with("octant", area, 2, 1), "\u{1cdcb}\u{1cde5}");
    assert_eq!(with("braille", area, 2, 1), "⣠⣾");
    assert_eq!(with("eighths", area, 4, 1), "▂▄▆█");
    assert_eq!(with("half", area, 4, 1), "▄▄██");
    assert_eq!(with("emoji", area, 4, 1), "████");
    let line = "graph { mode = 'line', values = { 1, 2, 3, 4 }, max = 4 }";
    assert_eq!(with("eighths", line, 4, 1), "▂▄▆█");

    let bar = |value: f64| format!("bar {{ value = {value}, max = 4 }}");
    assert_eq!(with("eighths", &bar(1.25), 4, 1), "█▎");
    assert_eq!(with("half", &bar(1.25), 4, 1), "█▌");
    assert_eq!(with("half", &bar(1.2), 4, 1), "█");
    assert_eq!(with("emoji", &bar(1.6), 4, 1), "██");
    let mark = "bar { low = 1, high = 1, max = 4 }";
    assert_eq!(with("box", mark, 4, 1), " │");
    assert_eq!(with("half", mark, 4, 1), " |");

    let lines =
        "row { border = 'heavy', dividers = 'single', text { value = 'a', cell_border = 'double' },
        text { value = 'b' } }";
    assert_eq!(with("half", lines, 5, 3), "+-+-+||a|b||+-+-+");
}

#[test]
fn a_held_graph_follows_the_glyph_sets() {
    let skin = Skin::new(
        "local held = graph { values = { 1, 2, 3, 4 }, max = 4 }
        local root = row { held, text { value = '!' } }
        surfaces.under = function() return root end
        surfaces.above = function() return text { value = tostring(held.measured.ch_width) } end",
    );
    let width = || {
        skin.frame_on(&[(Surface::Under, 9, 1), (Surface::Above, 9, 1)], None);
        skin.script.outline(Surface::Above).unwrap_or_default()
    };
    assert!(width().contains("\"2\""), "{}", width());
    assert_eq!(show(&skin, 9, 1), "⣠⣾!");
    skin.glyphs.set(sets("eighths"));
    assert!(width().contains("\"4\""), "{}", width());
    assert_eq!(show(&skin, 9, 1), "▂▄▆█!");
}

#[test]
fn the_sample_skin_draws() {
    let skin = Skin::new(SAMPLE);
    let task = |key: &str, status: &str, title: &str| Item {
        key: key.into(),
        fields: vec![
            ("status", MetricValue::Enum(status.into())),
            ("title", MetricValue::text(title)),
        ],
    };
    let tasks = vec![task("1", "completed", "one"), task("2", "pending", "two")];
    let all = [
        ("context.used", Percent(50.0)),
        ("limits.per5h", Percent(25.0)),
        ("git.branch", MetricValue::text("main")),
        ("tasks.list", MetricValue::Items(tasks)),
        ("system.cpu", Percent(75.0)),
        ("reaction.health", Count(2.0)),
    ];
    let mut shown = String::new();
    for (width, height) in [(10, 1), (80, 5)] {
        skin.frame_on(
            &[(Surface::Under, width, height), (Surface::Pane, 9, 5)],
            values(&all),
        );
        assert_eq!(skin.error(), "");
        assert_eq!(skin.script.error(Surface::Pane), None);
        shown += &skin.drawn(width, height);
    }
    assert_eq!(
        shown,
        "\
*50%
┌─ Usage ───────────────────────────┐ *                     x one
│C ██████████████               50% │ main                  - two
│5 ███████                      25% │                                          ⢰
│                                   │                       ##□□
└───────────────────────────────────┘
"
    );
}

#[test]
fn the_sides_of_an_anchor_may_be_functions() {
    let tree = "anchor { left = text { value = 'l' }, center = text { value = 'c' },
        right = function(s) return text { value = 'r', align = 'end' } end }";
    assert_eq!(show(&Skin::showing(tree), 7, 1), "l  c  r");
    let wrong = error("anchor { center = function() return nil end }");
    assert_eq!(
        wrong,
        "skin.luau:1: anchor takes an element as center, for its column is as wide as that"
    );
}

#[test]
fn everything_the_types_declare_is_there() {
    let types = include_str!("../../../skin-lib/types.d.luau");
    let names = types.lines().filter_map(|line| {
        let line = line.strip_prefix("declare ")?;
        let name = line.strip_prefix("function ").unwrap_or(line);
        name.split(['(', ':', '<'])
            .next()
            .filter(|n| !n.contains(' '))
    });
    let names: Vec<_> = names.collect();
    assert!(
        names.contains(&"grid") && names.contains(&"vars"),
        "{names:?}"
    );
    for name in names {
        Skin::new(&format!("assert({name} ~= nil, '{name}')"));
    }
}
