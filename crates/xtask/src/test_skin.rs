//! Tests of the page of `skins/test` that shows graphs alone.

use gamebar_core::glyph_sets::GlyphSets;
use gamebar_core::lua::Literal;
use gamebar_core::metrics::value::Values;
use gamebar_core::text::strip_ansi;

use crate::frames::Skin;
use crate::golden::repository;
use crate::play::play;

/// The skin as it is after `/game-bar skin set test graphs <is_on>`.
fn with_graphs(is_on: bool) -> Skin {
    let mut skin = Skin::open(&repository().join("skins/test")).unwrap();
    let mut vars = skin.manifest.vars.iter_mut();
    let graphs = vars.find(|v| v.param.name == "graphs").unwrap();
    graphs.param.default = Some(Literal::Flag(is_on));
    skin
}

/// Its frames of `seconds`, without their colours.
fn frames(is_on: bool, size: (usize, usize), seconds: u32) -> Vec<Vec<String>> {
    let mut frames = Vec::new();
    let steps = [(Values::default(), seconds)];
    play(
        &with_graphs(is_on),
        size,
        GlyphSets::default(),
        &steps,
        |_, lines| {
            frames.push(lines.iter().map(|l| strip_ansi(l)).collect());
        },
    );
    frames
}

/// How many dots high each half column of braille is, over all lines but the last `without`.
fn heights(lines: &[Vec<char>]) -> Vec<u32> {
    let width = lines.iter().map(Vec::len).max().unwrap_or(0);
    let height = |x: usize, half: u32| -> u32 {
        let cells = lines.iter().filter_map(|l| l.get(x));
        let dots = cells.filter(|c| ('\u{2800}'..='\u{28ff}').contains(*c));
        dots.map(|c| (*c as u32 & half).count_ones()).sum()
    };
    let all = (0..width).flat_map(|x| [height(x, 0x47), height(x, 0xb8)]);
    all.collect()
}

#[test]
fn numbers_run_through_the_graphs_from_nothing_to_the_top() {
    // One round is 38 numbers, two a second.
    let frames = frames(true, (120, 5), 19);
    let last = frames.last().unwrap();
    for title in ["octant", "braille", "block"] {
        assert!(last[0].contains(title), "{last:#?}");
    }
    let high: Vec<Vec<char>> = last[1..3].iter().map(|l| l.chars().collect()).collect();
    let shown = heights(&high);
    let shown: Vec<u32> = shown.into_iter().skip_while(|h| *h == 0).collect();
    let mut wanted = vec![
        1, 0, 0, 2, 0, 0, 3, 0, 0, 4, 0, 0, 5, 0, 0, 6, 0, 0, 7, 0, 0, 8, 0, 0,
    ];
    wanted.extend(1..=8);
    assert_eq!(shown[..wanted.len()], wanted, "{last:#?}");
}

#[test]
fn the_graphs_fit_every_room() {
    for size in [(20, 1), (58, 3), (80, 5), (300, 9)] {
        let frames = frames(true, size, 40);
        assert!(frames.last().unwrap()[0].contains("octant"), "{size:?}");
    }
}

#[test]
fn the_graphs_take_the_place_of_the_rest() {
    let [without, with] = [false, true].map(|is_on| frames(is_on, (200, 5), 2).pop().unwrap());
    assert!(without.concat().contains("clicks 0"), "{without:#?}");
    assert!(!with.concat().contains("clicks"), "{with:#?}");
}
