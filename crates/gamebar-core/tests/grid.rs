//! Where a grid puts its children, and the functions among them.

mod common;

use common::Skin;
use gamebar_core::lua::{Change, ErrorKind, Surface};
use gamebar_core::metrics::value::MetricValue::{Enum, Percent};

const T: &str = "local function t(value, props)
    props = props or {} props.value = value return text(props) end ";

/// The places of the texts of `tree` on `width` by `height` cells, by their number in the grid.
fn places(tree: &str, width: usize, height: usize) -> Vec<String> {
    let skin = Skin::new(&format!(
        "{T} surfaces.under = function() return {tree} end"
    ));
    skin.frame_on(&[(Surface::Under, width, height)], None);
    assert_eq!(skin.error(), "", "{tree}");
    lines(&skin)
}

/// The places without the grid itself and without the common start of their paths.
fn lines(skin: &Skin) -> Vec<String> {
    let all = skin.script.places(Surface::Under).unwrap();
    all.lines()
        .skip(1)
        .map(|l| l.replace("grid[", "[").replace(" text", ""))
        .collect()
}

#[test]
fn columns_divide_the_width() {
    let tree = "grid { column_defs = { 'auto', '*', '2*', 10 }, t'abcdefg', t'b', t'c', t'd' }";
    let want = [
        "[1] 0,0 7x5",
        "[2] 7,0 15x5",
        "[3] 22,0 28x5",
        "[4] 50,0 10x5",
    ];
    for _ in 0..3 {
        assert_eq!(places(tree, 60, 5), want);
    }
}

#[test]
fn children_flow_and_span() {
    let four = "column_defs = { 4, 4, 4, 4 }";
    let tree =
        format!("grid {{ {four}, t('a', {{ col_span = 2 }}), t'b', t('c', {{ col_span = 2 }}) }}");
    assert_eq!(
        places(&tree, 20, 5),
        ["[1] 0,0 8x1", "[2] 8,0 4x1", "[3] 0,1 8x1"]
    );
    let tree = format!("grid {{ {four}, t('a', {{ col = 3, row = 2 }}), t'b' }}");
    assert_eq!(places(&tree, 20, 5), ["[1] 8,0 4x1", "[2] 12,0 4x1"]);
    let tree = "grid { t'a', t'b' }";
    assert_eq!(places(tree, 20, 5), ["[1] 0,0 20x1", "[2] 0,1 20x1"]);
    let tree = "grid { row_defs = { 'auto' }, spacing = 2, t'abc', t'b' }";
    assert_eq!(places(tree, 20, 5), ["[1] 0,0 3x1", "[2] 5,0 1x1"]);
    let tree = "grid { row_defs = { '*', '*' }, t('a', { row_span = 2, ch_width = 3 }) }";
    assert_eq!(places(tree, 20, 5), ["[1] 0,0 3x5"]);
}

#[test]
fn a_child_lies_in_its_cell_as_it_says() {
    let of = |props: &str| {
        let tree = format!(
            "grid {{ column_defs = {{ 10 }}, row_defs = {{ 5 }}, t('abc', {{ {props} }}) }}"
        );
        places(&tree, 20, 5).remove(0)
    };
    assert_eq!(of(""), "[1] 0,0 10x5");
    assert_eq!(of("align = 'start', valign = 'start'"), "[1] 0,0 3x1");
    assert_eq!(of("align = 'center', valign = 'center'"), "[1] 3,2 3x1");
    assert_eq!(of("align = 'end', valign = 'end'"), "[1] 7,4 3x1");
    assert_eq!(of("max_ch_width = 4, max_ch_height = 2"), "[1] 0,0 4x2");
    assert_eq!(of("align = 'end', ch_width = 12"), "[1] 0,0 10x5");
}

#[test]
fn what_grows_takes_the_rest_of_its_direction() {
    let tree = "grid { row_defs = { 'auto' }, t'ab', t('b', { grow = 1 }), t('c', { grow = 2 }) }";
    assert_eq!(
        places(tree, 34, 5),
        ["[1] 0,0 2x1", "[2] 2,0 11x1", "[3] 13,0 21x1"]
    );
    let tree = "grid { t'a', t('b', { grow = 1 }) }";
    assert_eq!(places(tree, 9, 5), ["[1] 0,0 9x1", "[2] 0,1 9x4"]);
}

#[test]
fn a_text_between_the_cells_is_drawn_and_a_line_has_its_room() {
    let skin = Skin::new(&format!(
        "{T} surfaces.under = function() return grid {{ row_defs = {{ 'auto' }},
            dividers = {{ text = ' · ' }}, t'ab', t'c', t'' , t'd' }} end"
    ));
    skin.frame_on(&[(Surface::Under, 20, 1)], None);
    // One without content takes no room, and neither does its divider.
    assert_eq!(skin.drawn(20, 1), "ab · c · d\n");
    let tree =
        "grid { column_defs = { 'auto', 'auto' }, dividers = 'single', t'ab', t'c', t'd', t'e' }";
    assert_eq!(
        places(tree, 20, 5),
        ["[1] 0,0 2x1", "[2] 3,0 1x1", "[3] 0,2 2x1", "[4] 3,2 1x1"]
    );
}

#[test]
fn a_change_of_the_tracks_is_seen() {
    let skin = Skin::new(&format!(
        "{T} local g = grid {{ column_defs = {{ 3, 4, 5 }}, t'a', t'b', t'c' }}
        surfaces.under = function() return g end
        animate(function() wait(1) g.column_defs[2] = 9 wait(1) g.column_defs[3] = nil
            wait(1) g.column_defs = {{ 3, 9 }} end)"
    ));
    let widths = || {
        lines(&skin)
            .iter()
            .map(|l| l.rsplit(' ').next().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    skin.frame(None);
    assert_eq!(widths(), ["3x5", "4x5", "5x5"]);
    assert_eq!(skin.frame(None), Change::Size);
    assert_eq!(widths(), ["3x5", "9x5", "5x5"]);
    assert_eq!(skin.frame(None), Change::Size);
    assert_eq!(widths(), ["3x1", "9x1", "3x1"]);
    assert_eq!(skin.frame(None), Change::None);
}

#[test]
fn what_is_wrong_with_a_grid_is_said() {
    for (props, message) in [
        ("column_defs = 3", "column_defs: 3 is not a list of tracks"),
        (
            "column_defs = { 'x*' }",
            "column_defs: \"x*\" is not \"auto\", a number of cells or a share like \"2*\"",
        ),
        (
            "column_defs = { '0*' }",
            "column_defs: \"0*\" is not \"auto\", a number of cells or a share like \"2*\"",
        ),
        (
            "column_defs = { 1.5 }",
            "column_defs: 1.5 is not a whole number of cells up to 10000",
        ),
        (
            "dividers = 'thick'",
            "dividers: \"thick\" is not a line style or a table with a text",
        ),
        ("col = 0", "col: 0 is not a number from 1 to 1000"),
        (
            "row_span = 5000",
            "row_span: 5000 is not a number from 1 to 1000",
        ),
    ] {
        let skin = Skin::showing(&format!("grid {{ {props} }}"));
        skin.frame(None);
        assert_eq!(skin.error(), format!("under: grid: {message}"));
    }
}

/// A skin with two shares of the width, whose children are `first` and `second`.
fn halves(before: &str, first: &str, second: &str) -> Skin {
    Skin::new(&format!(
        "{T} calls = 0 {before}
        local g = grid {{ column_defs = {{ '*', '*' }}, {first}, {second} }}
        surfaces.under = function() return g end"
    ))
}

#[test]
fn a_function_gets_the_size_of_its_cell() {
    let count = "function(c) calls += 1 return t(`{calls} {c.ch_width}x{c.ch_height}`) end";
    let skin = halves("", count, "t''");
    let on = |width| {
        skin.frame_on(&[(Surface::Under, width, 5)], None);
        assert_eq!(skin.error(), "");
        skin.drawn(10, 1)
    };
    assert_eq!(on(20), "1 10x5\n");
    assert_eq!(on(20), "1 10x5\n");
    assert_eq!(on(17), "2 9x5\n");
    assert!(
        lines(&skin).contains(&"[1] 0,0 9x5".to_owned()),
        "{:?}",
        lines(&skin)
    );
}

#[test]
fn a_function_is_called_again_when_its_cell_changes_or_the_surface_is_built() {
    let skin = Skin::new(&format!(
        "{T} built, calls, seen = 0, 0, 'a'
        local g = grid {{ column_defs = {{ 'auto', '*' }}, row_defs = {{ '*' }}, t(metrics.git.pr),
            function(c) calls += 1 return t(`{{built}} {{calls}} {{c.ch_width}} {{seen}}`) end }}
        surfaces.under = function() built += 1 return g end
        animate(function() wait(4) seen = 'b' refresh() end)"
    ));
    let on = |pr: &str| {
        skin.refresh(&[("git.pr", Enum(pr.into()))]);
        assert_eq!(skin.error(), "");
        skin.drawn(20, 1)
    };
    assert_eq!(on("open"), "open1 1 76 a\n");
    assert_eq!(on("shut"), "shut1 1 76 a\n");
    assert_eq!(on("merged"), "merged1 2 74 a\n");
    assert_eq!(on("merged"), "merged1 2 74 a\n");
    // Its cell is the same, but the skin asked for the surface.
    on("merged");
    assert_eq!(on("merged"), "merged2 3 74 b\n");
}

#[test]
fn a_function_needs_a_cell_of_a_set_size() {
    for grid in [
        "column_defs = { 'auto', '*' }",
        "column_defs = { '*' }",
        "row_defs = { '*' }",
        "",
    ] {
        let skin = Skin::showing(&format!("grid {{ {grid}, function() end }}").replace("{ ,", "{"));
        skin.frame(None);
        let want = "under: grid[1]: a function needs a cell whose column and row are not \"auto\"";
        assert_eq!(skin.error(), want, "{grid}");
    }
    let skin = Skin::showing("grid { column_defs = { 4 }, row_defs = { 2 }, function() end }");
    skin.frame(None);
    assert_eq!(skin.error(), "");
}

#[test]
fn a_function_changes_only_what_it_returns() {
    let own = "function() local el = t'x' el.color = 'red' el.value = 'own' return el end";
    let message = |n| {
        format!("under: grid[{n}]: the function changed an element other than the one it returned")
    };
    let error = |before: &str, first: &str, second: &str| {
        let skin = halves(before, first, second);
        skin.frame(None);
        let error = skin.error();
        (skin, error)
    };
    let (skin, none) = error("", own, own);
    assert_eq!(
        (skin.drawn(80, 1).trim_end(), none.as_str()),
        (format!("own{}own", " ".repeat(37)).as_str(), "")
    );
    let sibling = "local b = t'b'";
    assert_eq!(
        error(sibling, "function() b.color = 'red' return t'a' end", "b").1,
        message(1)
    );
    // Reading its size first does not hide the change.
    let hidden = "function() b.value = 'long' local _ = b.measured return t'a' end";
    assert_eq!(error(sibling, hidden, "b").1, message(1));
    // One that changes what the other returned, after it and before it.
    let shared = "local el = t'x'";
    let (returns, changes) = (
        "function() return el end",
        "function(c) el.value = tostring(c.ch_width) return t'y' end",
    );
    assert_eq!(error(shared, returns, changes).1, message(2));
    // On no surface yet, so nobody knows that it is another one's.
    assert_eq!(error(shared, changes, returns).1, "");
}

#[test]
fn a_function_may_return_the_same_element_again() {
    let keeps = "function(c) el.value = `{c.ch_width}` local _ = el.measured return el end";
    let skin = halves("local el = t'x'", keeps, "t'b'");
    for width in [20, 30, 40] {
        skin.frame_on(&[(Surface::Under, width, 5)], None);
        assert_eq!(skin.error(), "");
        assert!(skin.drawn(width, 1).starts_with(&(width / 2).to_string()));
    }
}

#[test]
fn what_a_function_returned_lives_like_any_other_element() {
    let skin = halves(
        "",
        "function()
            local el = grid { t(metrics.context.used), t'0' }
            animate(function() for n = 1, 9 do wait(1) el[2].value = tostring(n) end end)
            calls += 1
            return el
        end",
        "function() return t(metrics.git.pr.value or 'none') end",
    );
    let values = |used, pr: &str| [("context.used", Percent(used)), ("git.pr", Enum(pr.into()))];
    skin.refresh(&values(1.0, "open"));
    assert!(skin.outline().contains("\"1%\""), "{}", skin.outline());
    skin.refresh(&values(2.0, "open"));
    let outline = skin.outline();
    for text in ["\"2%\"", "\"open\""] {
        assert!(outline.contains(text), "{outline}");
    }
    skin.refresh(&values(2.0, "open"));
    assert!(skin.outline().contains("\"1\""), "{}", skin.outline());
    // What the function read decides about the surface like what the surface function read.
    for pr in ["merged", "closed"] {
        skin.refresh(&values(2.0, pr));
        assert_eq!(skin.error(), "");
        assert!(skin.outline().contains(pr), "{}", skin.outline());
    }
}

#[test]
fn a_function_that_fails_or_misplaces_an_element_fails_the_surface() {
    let error = |before: &str, first: &str| {
        let skin = halves(before, first, "t'b'");
        skin.frame(None);
        assert_eq!(skin.outline(), "");
        skin.script.error(Surface::Under).unwrap()
    };
    assert!(
        error("", "function() error('broken') end")
            .message
            .contains("broken")
    );
    assert_eq!(
        error("", "function() while true do end end").kind,
        ErrorKind::Budget
    );
    assert_eq!(
        error("", "function() return 7 end").message,
        "under: grid[1] a number is not an element"
    );
    let endless =
        "local function f() return grid { column_defs = { '*' }, row_defs = { '*' }, f } end";
    assert!(error(endless, "f").message.contains("nest deeper"));
    let skin = halves("local el = t'x'", "function() return el end", "el");
    skin.frame(None);
    assert_eq!(
        skin.error(),
        "under: grid[1] text: the same element is placed twice"
    );
}

#[test]
fn a_child_over_several_tracks_has_all_the_room_it_needs() {
    // A track without anything of its own is still one when something lies over it.
    let tree = "grid { column_defs = { 'auto', 'auto' }, spacing = 1, t('X', { col_span = 2 }) }";
    assert_eq!(places(tree, 9, 1), ["[1] 0,0 1x1"]);
    // Unequal shares need no more together than equal ones.
    let tree = "grid { column_defs = { '*', '9*' }, t('X', { ch_width = 10, col_span = 2, priority = 1 }) }";
    assert_eq!(places(tree, 10, 1), ["[1] 0,0 10x1"]);
}

#[test]
fn what_is_left_out_for_its_height_leaves_its_width_too() {
    let skin = Skin::showing(
        "row { row_defs = { 'auto' }, bar { value = 100, grow = 1 },
            text { value = 'tall', ch_height = 2, min_ch_height = 2, priority = 1 } }",
    );
    skin.frame_on(&[(Surface::Under, 10, 1)], None);
    assert_eq!(skin.drawn(10, 1), "██████████\n");
    // The grid around it becomes narrower as well.
    let skin = Skin::showing(
        "row { row_defs = { 'auto' }, row { row_defs = { 'auto' },
                text { value = 'tall', ch_height = 2, min_ch_height = 2, priority = 1 },
                text { value = 'ab' } },
            bar { value = 100, grow = 1 } }",
    );
    skin.frame_on(&[(Surface::Under, 10, 1)], None);
    assert_eq!(skin.drawn(10, 1), "ab████████\n");
}
