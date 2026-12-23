//! What a grid draws around and beneath its children.

mod common;

use common::Skin;
use gamebar_core::lua::{Change, Surface};
use gamebar_core::metrics::value::MetricValue::Enum;

const T: &str = "local function t(value, props)
    props = props or {} props.value = value return text(props) end ";

fn shown(tree: &str, width: usize, height: usize) -> Skin {
    let skin = Skin::new(&format!(
        "{T} surfaces.under = function() return {tree} end"
    ));
    skin.frame_on(&[(Surface::Under, width, height)], None);
    assert_eq!(skin.error(), "", "{tree}");
    skin
}

fn drawn(tree: &str, width: usize, height: usize) -> String {
    shown(tree, width, height).drawn(width, height)
}

/// Lines as a test writes them: without the indentation, each ended.
fn lines(text: &str) -> String {
    let lines = text.trim().lines().map(str::trim);
    lines.map(|l| format!("{l}\n")).collect()
}

#[test]
fn a_border_has_a_header_a_footer_and_padding() {
    let tree = "grid { border = 'single', header = 'USAGE', footer = 'ok', footer_align = 'end',
        padding = 1, t'abc' }";
    let want = "
        ┌─ USAGE ──────────┐
        │                  │
        │ abc              │
        │                  │
        └───────────── ok ─┘";
    assert_eq!(drawn(tree, 20, 5), lines(want));
}

#[test]
fn a_title_has_its_room_in_the_line() {
    let of = |title: &str, align: &str, width| {
        let tree =
            format!("grid {{ border = 'single', header = '{title}', header_align = '{align}' }}");
        drawn(&tree, width, 2).lines().next().unwrap().to_owned()
    };
    assert_eq!(of("ab", "center", 12), "┌─── ab ───┐");
    assert_eq!(of("abcdef", "start", 9), "┌─ ab… ─┐");
    assert_eq!(of("abcdef", "start", 6), "┌────┐");
    assert_eq!(of("", "start", 6), "┌────┐");
    // A grid is as wide as its title needs, but may be narrower.
    let tree = "grid { column_defs = { 'auto', 'auto' }, spacing = 1,
        grid { border = 'single', header = 'title', t'a' }, t'x' }";
    assert_eq!(drawn(tree, 20, 1), "┌─ title ─┐ x\n");
    assert_eq!(
        drawn(tree, 8, 1),
        "┌─ … ─┐ x\n".replace("┌─ … ─┐", "┌────┐")
    );
}

#[test]
fn drawn_lines_join_the_border() {
    let tree = "grid { border = 'single', dividers = 'single', column_defs = { 2, 2 },
        t'a', t'b', t'c', t'd' }";
    let want = "
        ┌──┬──┐
        │a │b │
        ├──┼──┤
        │c │d │
        └──┴──┘";
    assert_eq!(drawn(tree, 7, 5), lines(want));
}

#[test]
fn a_text_between_the_cells_never_joins_the_border() {
    let tree = "grid { border = 'rounded', dividers = { text = ' │ ' }, row_defs = { 'auto' },
        t'a', t'b', t('c', { min_ch_width = 1, priority = 1 }) }";
    assert_eq!(
        drawn(tree, 11, 3),
        lines("╭─────────╮\n│a │ b │ c│\n╰─────────╯")
    );
    assert_eq!(
        drawn(tree, 10, 3),
        lines("╭────────╮\n│a │ b   │\n╰────────╯")
    );
}

#[test]
fn a_child_over_two_columns_has_no_line_through_it() {
    let tree = "grid { border = 'single', dividers = 'single', column_defs = { 2, 2 },
        t('wide', { col_span = 2 }), t'c', t'd' }";
    let want = "
        ┌─────┐
        │wide │
        ├──┬──┤
        │c │d │
        └──┴──┘";
    assert_eq!(drawn(tree, 7, 5), lines(want));
    let tree = "grid { dividers = { text = '|' }, column_defs = { 2, 2 },
        t('a', { col_span = 2 }), t'c', t'd' }";
    assert_eq!(drawn(tree, 7, 5), "a\nc |d\n\n\n\n");
}

#[test]
fn a_dropped_child_takes_its_lines_with_it() {
    let tree = "grid { border = 'single', dividers = 'single', row_defs = { 'auto' }, t'a',
        t('bbb', { min_ch_width = 3, priority = 1, cell_border = 'heavy' }), t'c' }";
    assert_eq!(drawn(tree, 9, 3), lines("┌─┲━━━┱─┐\n│a┃bbb┃c│\n└─┺━━━┹─┘"));
    assert_eq!(drawn(tree, 8, 3), lines("┌─┬────┐\n│a│c   │\n└─┴────┘"));
}

#[test]
fn a_dropped_child_is_not_highlighted_in_the_share_it_leaves() {
    let tree = "grid { border = 'single', dividers = 'single', column_defs = { '*', '*' }, t'a',
        t('bbbbb', { min_ch_width = 5, priority = 1, cell_border = 'heavy' }) }";
    assert_eq!(drawn(tree, 9, 3), lines("┌───┬───┐\n│a  │   │\n└───┴───┘"));
}

#[test]
fn the_stronger_of_two_highlighted_cells_wins() {
    let tree = "grid { border = 'single', dividers = 'single', column_defs = { 1, 1, 1 },
        t'a', t('b', { cell_border = 'heavy' }), t('c', { cell_border = 'double' }) }";
    let want = lines("┌─┲━┳═╗\n│a┃b┃c║\n└─┺━┻═╝");
    assert_eq!(drawn(tree, 7, 3), want);
    let turned = tree.replace("cell_border = 'heavy'", "cell_border = 'double'");
    let turned = turned.replacen(
        "t('c', { cell_border = 'double'",
        "t('c', { cell_border = 'heavy'",
        1,
    );
    assert_eq!(drawn(&turned, 7, 3), lines("┌─╦═┳━┓\n│a║b┃c┃\n└─╩═┻━┛"));
}

#[test]
fn a_highlight_is_seen_on_stronger_lines_and_has_its_colour() {
    let tree = "grid { border = 'heavy', dividers = 'heavy', border_color = '#010203',
        column_defs = { 1, 1 }, t('a', { cell_border = 'single', cell_color = '#0a0b0c' }), t'b' }";
    let skin = shown(tree, 5, 3);
    assert_eq!(skin.drawn(5, 3), lines("┌─┮━┓\n│a│b┃\n└─┶━┛"));
    let first = skin.ansi(5, 3).remove(0);
    let (high, plain) = first.split_once("38;2;1;2;3").expect("both colours");
    assert!(
        high.contains("38;2;10;11;12") && high.contains('┮'),
        "{first:?}"
    );
    assert!(plain.contains("━┓"), "{first:?}");
}

#[test]
fn a_frame_of_own_characters() {
    let own = "{ '1', '2', '3', '4', '5', '6', '7', '8' }";
    let tree = format!(
        "grid {{ border = {own}, dividers = 'single', column_defs = {{ 1, 1 }}, t'a', t'b', t'c', t'd' }}"
    );
    assert_eq!(drawn(&tree, 5, 5), "12223\n4a│b5\n4─┼─5\n4c│d5\n67778\n");
    let tree = tree.replace("t'a'", "t('a', { cell_border = 'single' })");
    assert_eq!(drawn(&tree, 5, 5), "┌─┐23\n│a│b5\n└─┼─5\n4c│d5\n67778\n");
}

#[test]
fn a_colour_alone_leaves_own_characters() {
    let tree = "grid { border = { '1', '2', '3', '4', '5', '6', '7', '8' }, column_defs = { 1 },
        t('a', { cell_color = '#0a0b0c' }) }";
    let skin = shown(tree, 3, 3);
    assert_eq!(skin.drawn(3, 3), "123\n4a5\n678\n");
    assert!(skin.ansi(3, 3)[0].contains("38;2;10;11;12m123"));
}

#[test]
fn colours_lie_inside_the_border_and_beneath_a_cell() {
    let tree =
        "grid { border = 'single', column_defs = { 3 }, fill = { '#ff0000', '#0000ff' }, t'abc' }";
    let line = shown(tree, 5, 3).ansi(5, 3).remove(1);
    for (color, text) in [("255;0;0", "a"), ("128;0;128", "b"), ("0;0;255", "c")] {
        let after = line.split_once(&format!("48;2;{color}")).expect(color).1;
        assert_eq!(
            after[after.find('m').unwrap() + 1..].chars().next(),
            text.chars().next(),
            "{line:?}"
        );
    }
    assert!(line.find('│') < line.find("48;2"), "{line:?}");
    // Up to the lines around it, with the empty room beside it.
    let tree = "grid { border = 'single', dividers = 'single', spacing = { ch_width = 2 },
        column_defs = { 1, 1 }, t('a', { cell_fill = '#010101' }), t'b' }";
    let skin = shown(tree, 7, 3);
    assert_eq!(skin.drawn(7, 3), lines("┌──┬──┐\n│a │ b│\n└──┴──┘"));
    let line = skin.ansi(7, 3).remove(1);
    let filled = line.split_once("48;2;1;1;1").unwrap().1;
    assert!(filled.split('│').next().unwrap().contains("a "), "{line:?}");
}

#[test]
fn children_of_one_cell_lie_over_each_other() {
    let tree =
        "grid { column_defs = { 4 }, t('abcd', { col = 1, row = 1 }), t('x', { col = 1, row = 1 }),
        t('z', { col = 1, row = 1, align = 'end' }) }";
    assert_eq!(drawn(tree, 4, 1), "xbcz\n");
}

#[test]
fn a_frame_around_what_a_function_returns() {
    let tree = "grid { border = 'single', column_defs = { 3 }, row_defs = { 1 },
        function() return t('abc', { cell_border = 'double' }) end }";
    assert_eq!(drawn(tree, 5, 3), lines("╔═══╗\n║abc║\n╚═══╝"));
}

#[test]
fn a_border_without_room_is_cut() {
    let tree =
        "grid { border = 'single', padding = 1, dividers = 'single', header = 'h', t'a', t'b' }";
    for width in 0..8 {
        for height in 0..8 {
            let skin = shown(tree, width, height);
            // One cell more than the surface has on both axes: nothing may be drawn there.
            let more = skin.drawn(width + 1, height + 1);
            let all: Vec<_> = more.lines().collect();
            assert_eq!(all[height], "", "{width}x{height}\n{more}");
            assert!(
                all.iter().all(|l| l.chars().count() <= width),
                "{width}x{height}\n{more}"
            );
        }
    }
    assert_eq!(drawn(tree, 1, 1), "┌\n");
    assert_eq!(
        drawn("grid { border = 'single', footer = 'f', t'a' }", 9, 1),
        "┌───────┐\n"
    );
    assert_eq!(drawn(tree, 3, 2), "┌─┐\n└─┘\n");
}

#[test]
fn a_new_style_or_title_is_seen() {
    let skin = Skin::new(&format!(
        "{T} local a = t('a', {{ priority = 1 }})
        local g = grid {{ border = 'single', header = metrics.git.pr, column_defs = {{ 12 }}, a }}
        surfaces.under = function() return g end
        animate(function() wait(2) a.cell_border = 'heavy' wait(1) g.border = 'double' a.cell_border = nil
            wait(1) g.border = nil end)"
    ));
    let on = |pr: &str| {
        let change = skin.refresh(&[("git.pr", Enum(pr.into()))]);
        assert_eq!(skin.error(), "");
        (change, skin.drawn(14, 1).trim_end().to_owned())
    };
    let first = on("open").1;
    assert!(first.starts_with("┌─ open ─"), "{first}");
    let second = on("shut").1;
    assert!(second.starts_with("┌─ shut ─"), "{second}");
    let (change, third) = on("shut");
    assert_eq!(change, Change::Look);
    assert!(third.starts_with("┏━ shut ━"), "{third}");
    assert!(on("shut").1.starts_with("╔═ shut ═"));
    assert_eq!(on("shut").1, "a");
}

#[test]
fn what_is_wrong_with_a_frame_is_said() {
    let border = "is not a line style or a table of 8 characters one cell wide";
    for (props, message) in [
        ("border = 'thick'", format!("border: \"thick\" {border}")),
        ("border = { '1', '2' }", format!("border: a table {border}")),
        (
            "border = { '1', '2', '3', '4', '5', '6', '7', '漢' }",
            format!("border: a table {border}"),
        ),
        (
            "border = { '1', '2', '3', '4', '5', '6', '7', '\\27' }",
            format!("border: a table {border}"),
        ),
        (
            "fill = {}",
            "fill: a table is not a colour or a list of colours".into(),
        ),
        (
            "fill = { 'red', 'reddish' }",
            "fill: \"reddish\" is not a colour".into(),
        ),
        (
            "cell_border = 'thick'",
            "cell_border: \"thick\" is not a line style".into(),
        ),
        (
            "padding = -1",
            "padding: -1 is not a whole number of cells up to 10000".into(),
        ),
    ] {
        let skin = Skin::showing(&format!("grid {{ {props} }}"));
        skin.frame(None);
        assert_eq!(skin.error(), format!("under: grid: {message}"));
    }
}

#[test]
fn a_part_of_a_grid_has_the_lines_of_the_whole() {
    let grid = "grid { border = 'double', dividers = 'single', ch_height = 11, ch_width = 9,
        column_defs = { 1, 1, 1, 1 }, row_defs = { 1, 1, 1, 1, 1 },
        text { value = 'a', row = 1, col = 1, col_span = 2 },
        text { value = 'b', row = 1, col = 3, row_span = 3 },
        text { value = 'c', row = 4, col = 2, cell_border = 'heavy' },
        text { value = 'd', row = 5, col = 1, col_span = 4 } }";
    let whole = Skin::showing(grid);
    whole.frame_on(&[(Surface::Under, 9, 11)], None);
    assert_eq!(whole.error(), "");
    let whole = whole.drawn(9, 11);
    let rows: Vec<&str> = whole.lines().collect();
    assert!(whole.contains('┃'), "{whole}");
    // A list shows its first, middle or last rows.
    for (align, up) in [("start", 0..=0), ("center", 3..=4), ("end", 7..=7)] {
        let part = Skin::showing(&format!(
            "list {{ ch_height = 4, scroll_step = 1, focus = 1, focus_align = '{align}', {grid} }}"
        ));
        part.frame_on(&[(Surface::Under, 9, 4)], None);
        assert_eq!(part.error(), "");
        let drawn = part.drawn(9, 4);
        let drawn: Vec<_> = drawn.lines().collect();
        let is_there = up.clone().any(|up| drawn == rows[up..up + 4]);
        assert!(is_there, "{align} {drawn:#?}\n{whole}");
    }
}
