//! Sharing room along one axis, and the container settings that place what was shared: a list's
//! `align`, an anchor's `balance = "free"`, a grid's `columns` and a box's `title_align`. Ported
//! from test/nodes/share.test.mjs.

mod common;

use common::{Opts, TestHost, build, draw, raw_sample};
use gamebar_core::nodes::containers::share::{Claim, share};

fn kid(min: f64, nat: f64) -> Claim {
    Claim {
        min,
        nat,
        max: f64::INFINITY,
        grow: 0.0,
        step: 0.0,
    }
}

fn grow(mut c: Claim, g: f64) -> Claim {
    c.grow = g;
    c
}

fn max(mut c: Claim, m: f64) -> Claim {
    c.max = m;
    c
}

fn step(mut c: Claim, s: f64) -> Claim {
    c.step = s;
    c
}

#[test]
fn share_cases() {
    let cases: Vec<(&str, Vec<Claim>, f64, Vec<f64>)> = vec![
        (
            "room to spare and no grow: natural sizes",
            vec![kid(1.0, 3.0), kid(1.0, 2.0)],
            10.0,
            vec![3.0, 2.0],
        ),
        (
            "spare room goes to grow by weight, 2:1",
            vec![grow(kid(0.0, 2.0), 2.0), grow(kid(0.0, 2.0), 1.0)],
            10.0,
            vec![6.0, 4.0],
        ),
        (
            "a grow child stops at its max; the rest goes on to the others",
            vec![max(grow(kid(0.0, 2.0), 1.0), 4.0), grow(kid(0.0, 2.0), 1.0)],
            10.0,
            vec![4.0, 6.0],
        ),
        (
            "less than a column per weight: handed out one by one from the first",
            vec![grow(kid(0.0, 0.0), 1.0), grow(kid(0.0, 0.0), 1.0)],
            1.0,
            vec![1.0, 0.0],
        ),
        (
            "short of room: the same share of its range",
            vec![kid(2.0, 6.0), kid(2.0, 6.0)],
            8.0,
            vec![4.0, 4.0],
        ),
        (
            "a column left over goes to the earliest",
            vec![kid(2.0, 6.0), kid(2.0, 6.0)],
            9.0,
            vec![5.0, 4.0],
        ),
        (
            "a stepped child shrinks in whole steps; the leftover goes to the next",
            vec![step(kid(2.0, 8.0), 3.0), kid(0.0, 4.0)],
            8.0,
            vec![5.0, 3.0],
        ),
        (
            "at or below the minimum, every child at its minimum",
            vec![kid(2.0, 6.0), kid(3.0, 6.0)],
            4.0,
            vec![2.0, 3.0],
        ),
        (
            "short of room, a child that grows gives first",
            vec![grow(kid(3.0, 12.0), 1.0), kid(3.0, 5.0)],
            14.0,
            vec![9.0, 5.0],
        ),
        (
            "once the growing child is at its minimum, the others shrink",
            vec![grow(kid(3.0, 12.0), 1.0), kid(3.0, 5.0)],
            7.0,
            vec![3.0, 4.0],
        ),
        (
            "growing children share what is left by their own ranges",
            vec![
                grow(kid(2.0, 10.0), 1.0),
                grow(kid(2.0, 6.0), 1.0),
                kid(4.0, 4.0),
            ],
            12.0,
            vec![5.0, 3.0, 4.0],
        ),
        // The Minecraft hearts and hunger: meters whose gaps grow in whole steps of count - 1.
        (
            "children that grow in steps get spare room a step at a time, the least grown first",
            vec![
                step(max(grow(kid(10.0, 19.0), 1.0), 28.0), 9.0),
                step(max(grow(kid(20.0, 20.0), 1.0), 29.0), 9.0),
            ],
            56.0,
            vec![19.0, 29.0],
        ),
        (
            "with room for every step, each reaches its max",
            vec![
                step(max(grow(kid(10.0, 19.0), 1.0), 28.0), 9.0),
                step(max(grow(kid(20.0, 20.0), 1.0), 29.0), 9.0),
            ],
            75.0,
            vec![28.0, 29.0],
        ),
        (
            "short of room, what rounding leaves goes to the child furthest from its natural size",
            vec![step(kid(10.0, 28.0), 9.0), step(kid(20.0, 29.0), 9.0)],
            56.0,
            vec![19.0, 29.0],
        ),
    ];
    for (what, kids, room, want) in cases {
        assert_eq!(share(&kids, room), want, "{what}: {room}");
    }
}

fn draw_skin(host: &mut TestHost, name: &str, toml: &str, width: f64) -> Vec<String> {
    let f = build(host, &format!("[skin.{name}]\nroot = \"root\"\n{toml}"));
    let o = Opts {
        width,
        rows: f64::INFINITY,
        values: raw_sample(),
        now: 1793500000.0,
        ..Opts::default()
    };
    draw(host, &f, name, o).text
}

/// The UTF-16 index of `needle` in `hay`, as JavaScript's indexOf, or -1.
fn index_of(hay: &str, needle: &str) -> i64 {
    match hay.find(needle) {
        Some(i) => hay[..i].encode_utf16().count() as i64,
        None => -1,
    }
}

#[test]
fn container_settings() {
    let mut host = TestHost::new();
    let mut list = |align: &str| {
        draw_skin(
            &mut host,
            "list",
            &format!(
                "[element.root]\nkind = \"list\"\nwidth = 20\nalign = \"{align}\"\nchildren = [{{ kind = \"label\", text = \"ab\" }}]\n"
            ),
            20.0,
        )[0]
        .clone()
    };
    assert_eq!(
        index_of(&list("start"), "ab"),
        0,
        "a list aligned start puts its child first"
    );
    assert_eq!(
        index_of(&list("center"), "ab"),
        9,
        "centred, in the middle of the spare room"
    );
    assert_eq!(
        index_of(&list("end"), "ab"),
        18,
        "aligned end, at the far end"
    );

    let mut anchor = |balance: &str| {
        draw_skin(
            &mut host,
            "anchor",
            &format!(
                "[element.root]\nkind = \"anchor\"\nbalance = \"{balance}\"\nleft = {{ kind = \"label\", text = \"LLLLLL\" }}\n\
                 center = {{ kind = \"label\", text = \"C\" }}\nright = {{ kind = \"label\", text = \"R\" }}\n"
            ),
            20.0,
        )[0]
        .clone()
    };
    assert_eq!(
        index_of(&anchor("mirror"), "C"),
        9,
        "a mirrored anchor: centre at floor((20 - 1) / 2)"
    );
    assert_eq!(
        index_of(&anchor("free"), "C"),
        6,
        "a free anchor: centre right after the left side"
    );

    let grid = draw_skin(
        &mut host,
        "grid",
        "[element.root]\nkind = \"grid\"\ncolumns = 2\nlines = \"none\"\nchildren = [{ kind = \"label\", text = \"1\" }, \
         { kind = \"label\", text = \"2\" }, { kind = \"label\", text = \"3\" }, { kind = \"label\", text = \"4\" }]\n",
        40.0,
    );
    let in_order = |l: &str, a: &str, b: &str| l.find(a).zip(l.find(b)).is_some_and(|(x, y)| x < y);
    assert_eq!(grid.len(), 2, "{grid:?}");
    assert!(
        in_order(&grid[0], "1", "2") && in_order(&grid[1], "3", "4"),
        "{grid:?}"
    );
    assert!(
        !grid[0].contains('3') && !grid[0].contains('4'),
        "columns = 2 draws two rows of two"
    );

    let mut bx = |align: &str, border: &str| {
        draw_skin(
            &mut host,
            "box",
            &format!(
                "[element.root]\nkind = \"box\"\nwidth = 16\ntitle = \"T\"\ntitle_align = \"{align}\"\n{border}\
                 children = [{{ kind = \"label\", text = \"x\" }}]\n"
            ),
            16.0,
        )[0]
        .clone()
    };
    let light = "border = \"light\"\n";
    let (s, c, e) = (
        index_of(&bx("start", light), "T"),
        index_of(&bx("center", light), "T"),
        index_of(&bx("end", light), "T"),
    );
    assert!(
        s < c && c < e,
        "a box's title moves with title_align: start {s}, center {c}, end {e}"
    );
    let (bs, bc, be) = (
        index_of(&bx("start", ""), "T"),
        index_of(&bx("center", ""), "T"),
        index_of(&bx("end", ""), "T"),
    );
    assert_eq!(
        (bs, bc, be),
        (0, 7, 15),
        "a box without a border moves its title too"
    );
}
