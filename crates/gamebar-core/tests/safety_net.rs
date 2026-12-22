//! What gives way when a tree does not fit its surface.

mod common;

use common::Skin;
use gamebar_core::lua::Surface;

const T: &str = "local function t(value, props)
    props = props or {} props.value = value return text(props) end
    local function row(g) g.row_defs = { 'auto' } return grid(g) end ";

fn drawn(tree: &str, width: usize, height: usize) -> String {
    let skin = Skin::new(&format!(
        "{T} surfaces.under = function() return {tree} end"
    ));
    skin.frame_on(&[(Surface::Under, width, height)], None);
    assert_eq!(skin.error(), "", "{tree}");
    skin.drawn(width, height)
}

#[test]
fn texts_shrink_before_anything_is_dropped() {
    let tree = "row { spacing = 1, t'abcdef', t('ghijkl', { priority = 1 }) }";
    assert_eq!(drawn(tree, 13, 1), "abcdef ghijkl\n");
    assert_eq!(drawn(tree, 11, 1), "abcd… ghij…\n");
    assert_eq!(drawn(tree, 3, 1), "… …\n");
    assert_eq!(drawn(tree, 2, 1), "a…\n");
}

#[test]
fn the_lowest_priority_goes_first_with_its_divider() {
    let tree = "row { dividers = { text = ' | ' },
        t('aaa', { min_ch_width = 3 }), t('bbb', { min_ch_width = 3, priority = 2 }),
        t('ccc', { min_ch_width = 3, priority = 1 }), t('ddd', { min_ch_width = 3, priority = 3 }) }";
    assert_eq!(drawn(tree, 21, 1), "aaa | bbb | ccc | ddd\n");
    assert_eq!(drawn(tree, 20, 1), "aaa | bbb | ddd\n");
    assert_eq!(drawn(tree, 14, 1), "aaa | ddd\n");
    assert_eq!(drawn(tree, 8, 1), "aaa\n");
    // What is not optional is cut.
    assert_eq!(drawn(tree, 2, 1), "a…\n");
}

#[test]
fn of_equal_ones_the_last_goes_first() {
    let tree = "row { t('aa', { min_ch_width = 2, priority = 1 }), t('bb', { min_ch_width = 2, priority = 1 }) }";
    assert_eq!(drawn(tree, 3, 1), "aa\n");
}

#[test]
fn the_priority_counts_in_the_whole_tree() {
    let tree = "row { row { t('aa', { min_ch_width = 2, priority = 1 }), t('bb', { min_ch_width = 2, priority = 3 }) },
        t('cc', { min_ch_width = 2, priority = 2 }) }";
    assert_eq!(drawn(tree, 5, 1), "bbcc\n");
    assert_eq!(drawn(tree, 3, 1), "bb\n");
}

#[test]
fn only_what_makes_the_need_smaller_is_dropped() {
    // The short one is as wide as its column only because of the long one.
    let tree = "grid { t('a', { priority = 1 }), t('bbbbbb', { min_ch_width = 6, priority = 2 }) }";
    assert_eq!(drawn(tree, 4, 2), "a\n\n");
    // In the height both would do, and the lower one goes.
    let tree = "grid { t('a', { priority = 1 }), t('b', { priority = 2 }) }";
    assert_eq!(drawn(tree, 4, 1), "b\n");
}

#[test]
fn widths_are_settled_again_without_the_dropped_one() {
    let tree =
        "row { t('abcdef', { min_ch_width = 2 }), t('xxxxx', { min_ch_width = 5, priority = 1 }) }";
    assert_eq!(drawn(tree, 7, 1), "a…xxxxx\n");
    assert_eq!(drawn(tree, 6, 1), "abcdef\n");
    // One dropped in the cell of a share gives its room to the content beside it too.
    let tree = "grid { column_defs = { 'auto', '*' }, t('abcdef', { min_ch_width = 2 }),
        t('xxxxx', { min_ch_width = 5, priority = 1 }) }";
    assert_eq!(drawn(tree, 6, 1), "abcdef\n");
}

#[test]
fn the_height_drops_rows_and_leaves_the_widths() {
    let tree = "grid { t('one', { priority = 3 }), t('two', { priority = 1 }), t'three',
        t('four', { priority = 2 }), t'five', t'six', t'seven' }";
    assert_eq!(
        drawn(tree, 10, 7),
        "one\ntwo\nthree\nfour\nfive\nsix\nseven\n"
    );
    assert_eq!(drawn(tree, 10, 5), "one\nthree\nfive\nsix\nseven\n");
    assert_eq!(drawn(tree, 10, 4), "three\nfive\nsix\nseven\n");
    assert_eq!(drawn(tree, 10, 2), "three\nfive\n");
}

#[test]
fn a_cut_text_ends_as_it_says() {
    let of = |ellipsis| {
        drawn(
            &format!("t('abcdefgh', {{ ellipsis = '{ellipsis}' }})"),
            5,
            1,
        )
    };
    assert_eq!(
        ["none", "left", "middle", "right"].map(of),
        ["abcde\n", "…efgh\n", "ab…gh\n", "abcd…\n"]
    );
    assert_eq!(drawn("t'abcdefgh'", 5, 1), "abcd…\n");
}

#[test]
fn nothing_leaves_a_surface_however_small() {
    let tree = "row { spacing = 1, dividers = { text = '||' }, t('漢字', { ch_width = 4 }),
        grid { column_defs = { 9, '*' }, t'x', t'y', t'z' }, t('end', { priority = 1 }) }";
    let skin = Skin::new(&format!(
        "{T} surfaces.under = function() return {tree} end"
    ));
    for width in 0..30 {
        for height in 0..4 {
            skin.frame_on(&[(Surface::Under, width, height)], None);
            assert_eq!(skin.error(), "");
            for line in skin.script.places(Surface::Under).unwrap().lines() {
                let mut words = line.rsplit(' ');
                let (size, at) = (words.next().unwrap(), words.next().unwrap());
                let number = |s: &str| s.parse::<usize>().unwrap();
                let (w, h) = size.split_once('x').unwrap();
                let (x, y) = at.split_once(',').unwrap();
                let is_text = line.contains("divider");
                assert!(
                    is_text || number(x) + number(w) <= width,
                    "{width}x{height}: {line}"
                );
                assert!(number(y) + number(h) <= height, "{width}x{height}: {line}");
            }
        }
    }
}

#[test]
fn a_dropped_one_in_a_set_column_leaves_its_room() {
    let tree = "grid { column_defs = { '*', 3 }, t'abcdef',
        t('xxxxx', { min_ch_width = 5, priority = 1 }) }";
    assert_eq!(drawn(tree, 6, 1), "abcdef\n");
}

#[test]
fn a_tree_made_to_be_hard_is_given_up() {
    // None of the first ones helps, and after each of the others they are all tried again.
    let skin = Skin::new(&format!(
        "{T} local g = {{ row_defs = {{ 'auto' }}, t('x', {{ col = 1, row = 1, min_ch_width = 5 }}) }}
        for i = 1, 900 do
            table.insert(g, t('x', {{ col = 1, row = 1, min_ch_width = 5, priority = 1 }}))
            table.insert(g, t('x', {{ col = i + 1, row = 1, min_ch_width = 5, priority = 2 }}))
        end
        g = grid(g)
        surfaces.under = function() return g end"
    ));
    skin.frame_on(&[(Surface::Under, 20, 5)], None);
    assert_eq!(skin.error(), "");
    let work = skin.script.counts().work;
    assert!((200_000..250_000).contains(&work), "{work}");
}
