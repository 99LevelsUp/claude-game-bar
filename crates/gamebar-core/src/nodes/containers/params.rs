//! The parameters of the containers.

use crate::js::{Obj, Value};
use crate::nodes::schema::{MAX_COLUMNS, PLACES, Param, Schema, param};

fn node(meaning: &'static str) -> Param {
    param("node", Value::Null, meaning)
}

const PLACE_MEANINGS: [&str; 9] = [
    "The node in the top left place",
    "The node in the top place",
    "The node in the top right place",
    "The node in the left place",
    "The node in the center place",
    "The node in the right place",
    "The node in the bottom left place",
    "The node in the bottom place",
    "The node in the bottom right place",
];

pub fn anchor_params() -> Schema {
    let mut s: Schema = PLACES
        .iter()
        .zip(PLACE_MEANINGS)
        .map(|(p, m)| (*p, node(m)))
        .collect();
    s.push((
        "balance",
        param("text", Value::str("mirror"), "mirror: both side columns equally wide, the centre exactly in the middle; free: each side takes what it needs")
            .allowed(&["mirror", "free"]),
    ));
    s.push((
        "gravity",
        param(
            "text",
            Value::str("in"),
            "in pulls each place's content toward the centre, out pushes it to the edges",
        )
        .allowed(&["in", "out"]),
    ));
    s.push((
        "place_align",
        param(
            "map",
            Value::Obj(Obj::new()),
            "Overrides where one place aligns its content: { left = \"start\" }",
        ),
    ));
    s
}

pub fn list_params() -> Schema {
    vec![
        ("children", param("nodes", Value::Arr(vec![]), "The children, in order")),
        ("direction", param("text", Value::str("horizontal"), "The main axis").allowed(&["horizontal", "vertical"])),
        ("align", param("text", Value::str("start"), "Where the children sit along the main axis when there is room to spare").allowed(&["start", "center", "end", "between"])),
        ("cross", param("text", Value::str("start"), "Where each child sits across the main axis; stretch gives every child the list's full cross size").allowed(&["start", "center", "end", "stretch"])),
        ("gap", param("integer", Value::Num(0.0), "Room between children").min(0.0).max(MAX_COLUMNS).measured()),
        ("separator", param("text", Value::str(""), "A glyph drawn in each gap").measured()),
        ("cut", param("text", Value::Null, "The end that loses children first; the default is the open end, away from align").allowed(&["start", "end"])),
    ]
}

pub fn box_params() -> Schema {
    let mut s = list_params();
    s.extend([
        ("title", param("text", Value::str(""), "The box's name; empty means no title").measured()),
        ("title_align", param("text", Value::str("center"), "Where the title sits").allowed(&["start", "center", "end"])),
        ("title_color", param("color", Value::Null, "The title's colour; the box's colour when not set").keywords(&[])),
        ("fill", param("color", Value::str("none"), "A background behind the whole box").keywords(&["none"])),
        ("border", param("text", Value::str("none"), "A frame around the box: none, or a line set (light, heavy, double, rounded, ascii, or one of the game's)")),
        ("border_color", param("color", Value::Null, "The frame's colour")),
        ("padding", param("integer", Value::Num(0.0), "Room inside the frame on the left and the right").min(0.0).max(MAX_COLUMNS).measured()),
    ]);
    s
}

pub fn grid_params() -> Schema {
    vec![
        (
            "children",
            param(
                "nodes",
                Value::Arr(vec![]),
                "The cells' nodes, left to right, `columns` per row",
            ),
        ),
        (
            "columns",
            param(
                "integer",
                Value::Null,
                "Cells per row; all children in one row when not set",
            )
            .min(1.0)
            .max(MAX_COLUMNS)
            .measured(),
        ),
        (
            "lines",
            param(
                "text",
                Value::str("light"),
                "The lines around and between the cells: a line set, or none",
            ),
        ),
        (
            "line_color",
            param("color", Value::Null, "The colour of the lines"),
        ),
        (
            "fill",
            param("color", Value::str("none"), "The background of the cells").keywords(&["none"]),
        ),
        (
            "selected_lines",
            param(
                "text",
                Value::Null,
                "The lines around a selected cell; the same set as lines when not set",
            ),
        ),
        (
            "selected_color",
            param(
                "color",
                Value::Null,
                "The colour of the lines around a selected cell",
            ),
        ),
        (
            "selected_fill",
            param(
                "color",
                Value::Null,
                "The background of a selected cell; the same as fill when not set",
            )
            .keywords(&["none"]),
        ),
        (
            "cell_align",
            param(
                "text",
                Value::str("center"),
                "Where a child sits inside its cell",
            )
            .allowed(&PLACES),
        ),
        (
            "cut",
            param(
                "text",
                Value::str("end"),
                "Which cells go first when the grid is too small",
            )
            .allowed(&["start", "end"]),
        ),
    ]
}

pub fn layers_params() -> Schema {
    vec![(
        "children",
        param("nodes", Value::Arr(vec![]), "The layers, the lowest first"),
    )]
}

pub fn switch_params() -> Schema {
    vec![
        (
            "cases",
            param(
                "cases",
                Value::Arr(vec![]),
                "The alternatives in order: { when, node }, a case without when is the else",
            ),
        ),
        (
            "children",
            param(
                "nodes",
                Value::Arr(vec![]),
                "Shorthand for cases without when: the first alternative that fits",
            ),
        ),
    ]
}
