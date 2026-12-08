//! The `grid` container: equal cells in N columns, with lines and selected cells.
//!
//! A cell is as wide as the widest child's natural width and never narrower than the widest
//! child's minimum; all cells shrink together, so one cell is never wider than another. With lines
//! the grid adds one column between cells and on both edges, and one row between cell rows and
//! above and below.

use std::collections::BTreeSet;

use super::Dc;
use super::list::{line_at, visible};
use crate::js::Value;
use crate::layout::fit::{Extra, Placed};
use crate::nodes::lines::{Arms, joint_char, line_set};
use crate::nodes::paint::{Rgb, bg_esc, blank, block, count, fg_esc, plain_rgb, repeat, rgb_of};
use crate::nodes::schema::is_integer;
use crate::nodes::{Room, Size, SizeCtx, jmax, jmax_all, jmin};
use crate::skin::resolve::Tree;

const RESET_FG: &str = "\x1b[39m";

/// What the grid measures and places with.
pub struct Shape {
    pub vis: Vec<usize>,
    pub n: f64,
    pub cols: f64,
    pub rows: f64,
    pub lined: bool,
    pub line_cols: f64,
    pub line_rows: f64,
    pub cell_min: f64,
    pub cell_nat: f64,
    pub cell_rows: f64,
    pub cell_min_rows: f64,
}

pub fn grid_shape(r: usize, ctx: &mut dyn SizeCtx) -> Shape {
    let vis = visible(r, ctx);
    let n = vis.len() as f64;
    let p = &ctx.node(r).p;
    // `r.p.columns ?? n`
    let columns = match p.at("columns") {
        Value::Undefined | Value::Null => n,
        v => v.to_number(),
    };
    let cols = jmax(1.0, jmin(columns, if n != 0.0 { n } else { 1.0 }));
    let rows = if n != 0.0 { (n / cols).ceil() } else { 0.0 };
    let lined = p.at("lines").as_str() != Some("none") || !matches!(p.at("lines"), Value::Str(_));
    let s: Vec<Size> = vis
        .iter()
        .map(|&k| ctx.size(k).unwrap_or(Size::ZERO))
        .collect();
    let max = |f: fn(&Size) -> f64| {
        if s.is_empty() {
            0.0
        } else {
            jmax_all(s.iter().map(f))
        }
    };
    let has = n != 0.0;
    Shape {
        line_cols: if lined && has { cols + 1.0 } else { 0.0 },
        line_rows: if lined && has { rows + 1.0 } else { 0.0 },
        cell_min: max(|x| x.min),
        cell_nat: max(|x| x.nat),
        cell_rows: max(|x| x.rows),
        cell_min_rows: max(|x| x.min_rows),
        vis,
        n,
        cols,
        rows,
        lined,
    }
}

pub fn measure(r: usize, ctx: &mut dyn SizeCtx) -> Size {
    let g = grid_shape(r, ctx);
    if g.n == 0.0 {
        return Size::ZERO;
    }
    let nat = g.cols * g.cell_nat + g.line_cols;
    Size::new(
        g.cols * g.cell_min + g.line_cols,
        nat,
        nat,
        g.rows * g.cell_rows + g.line_rows,
        g.rows * g.cell_min_rows + g.line_rows,
    )
}

pub fn rooms(r: usize, room: Room, ctx: &mut dyn SizeCtx) -> Vec<(usize, Room)> {
    let g = grid_shape(r, ctx);
    let h = match room.h {
        Some(h) if g.rows != 0.0 => Some(((h - g.line_rows) / g.rows).floor()),
        _ => None,
    };
    g.vis
        .into_iter()
        .map(|k| (k, Room { w: None, h }))
        .collect()
}

/// What the draw needs of a placed grid.
#[derive(Clone, Debug, PartialEq)]
pub struct GridPlace {
    pub cell_w: f64,
    pub cell_h: f64,
    pub cols: f64,
    pub rows: f64,
    pub lined: bool,
}

pub fn place(r: usize, w: f64, h: f64, ctx: &mut dyn SizeCtx) -> (Vec<(usize, f64, f64)>, Extra) {
    let g = grid_shape(r, ctx);
    if g.n == 0.0 {
        return (
            Vec::new(),
            Extra::Grid(GridPlace {
                cell_w: 0.0,
                cell_h: 0.0,
                cols: 0.0,
                rows: 0.0,
                lined: false,
            }),
        );
    }
    let cell_w = jmax(
        g.cell_min,
        jmin(g.cell_nat, ((w - g.line_cols) / g.cols).floor()),
    );
    let cell_h = jmax(
        g.cell_min_rows,
        jmin(g.cell_rows, ((h - g.line_rows) / g.rows).floor()),
    );
    let kids = g
        .vis
        .iter()
        .map(|&k| {
            let s = ctx.size(k).unwrap_or(Size::ZERO);
            (
                k,
                jmax(jmin(s.nat, cell_w), jmin(s.min, cell_w)),
                jmax(jmin(s.rows, cell_h), jmin(s.min_rows, cell_h)),
            )
        })
        .collect();
    (
        kids,
        Extra::Grid(GridPlace {
            cell_w,
            cell_h,
            cols: g.cols,
            rows: g.rows,
            lined: g.lined,
        }),
    )
}

/// A place name as (horizontal, vertical) alignment.
pub fn place_align(place: &str) -> (&'static str, &'static str) {
    let v = if place.starts_with("top") {
        "start"
    } else if place.starts_with("bottom") {
        "end"
    } else {
        "center"
    };
    let hz = if place.ends_with("left") {
        "start"
    } else if place.ends_with("right") {
        "end"
    } else {
        "center"
    };
    (hz, v)
}

/// The cells a grid's script selects: one index, or a list of indices or child ids. An index
/// counts the cells drawn, the `children` the script was given; an id names a child, and a child
/// that is not drawn selects nothing.
pub fn selected_cells(tree: &Tree, pl: &Placed, selected: &Value) -> BTreeSet<usize> {
    let mut out = BTreeSet::new();
    if selected.is_nullish() {
        return out;
    }
    let list: Vec<Value> = match selected {
        Value::Arr(a) => a.clone(),
        v => vec![v.clone()],
    };
    let shown: Vec<usize> = pl.kids.iter().map(|k| k.r).collect();
    for s in &list {
        if is_integer(s) {
            let i = s.to_number();
            if i >= 0.0 && i < shown.len() as f64 {
                out.insert(i as usize);
            }
        } else if let Value::Str(id) = s
            && let Some(i) = shown.iter().position(|&k| tree.nodes[k].id == *id)
        {
            out.insert(i);
        }
    }
    out
}

pub fn draw(pl: &Placed, dc: &mut Dc) -> Result<Vec<String>, String> {
    let (w, h) = (pl.w, pl.h);
    let p = dc.params;
    if pl.kids.is_empty() {
        return Ok((0..count(h)).map(|_| blank(w)).collect());
    }
    let Extra::Grid(gp) = &pl.extra else {
        return Err("a grid was placed without its cells".into());
    };
    let n = pl.kids.len() as i64;
    let c = gp.cols as i64;
    let rn = gp.rows as i64;
    let (cw, ch) = (gp.cell_w, gp.cell_h);
    let no_script = Value::Undefined;
    let selected = dc.script.map(|s| s.get("selected")).unwrap_or(&no_script);
    let sel = selected_cells(dc.tree, pl, selected);
    let cell_at = |row: i64, col: i64| -> i64 {
        let i = row * c + col;
        if row >= 0 && col >= 0 && col < c && i < n {
            i
        } else {
            -1
        }
    };
    let is_sel = |i: i64| i >= 0 && sel.contains(&(i as usize));
    let plain = line_set(p.at("lines"), dc.lines);
    // `p.selected_lines || p.lines`
    let sel_name = if p.at("selected_lines").truthy() {
        p.at("selected_lines")
    } else {
        p.at("lines")
    };
    let picked = line_set(sel_name, dc.lines).or_else(|| plain.clone());
    let line_ink = fg_esc(
        rgb_of(p.at("line_color")).unwrap_or_else(|| plain_rgb(dc.color, [139.0, 139.0, 139.0])),
    );
    let pick_ink = fg_esc(rgb_of(p.at("selected_color")).unwrap_or([255.0, 255.0, 255.0]));
    let fill_rgb: Option<Rgb> = if p.at("fill").truthy() && p.at("fill").as_str() != Some("none") {
        rgb_of(p.at("fill"))
    } else {
        None
    };
    let sel_fill: Option<Rgb> = if p.at("selected_fill").as_str() == Some("none") {
        None
    } else {
        rgb_of(p.at("selected_fill")).or(fill_rgb)
    };
    // Each cell's node is drawn on the cell's fill, like a box's content on its fill.
    let mut drawn: Vec<Vec<String>> = Vec::new();
    for (i, k) in pl.kids.iter().enumerate() {
        let on = if is_sel(i as i64) { sel_fill } else { fill_rgb };
        drawn.push((dc.draw_kid)(k, on)?);
    }
    let (h_align, v_align) = place_align(p.at("cell_align").as_str().unwrap_or(""));
    let restore = dc.restore.clone();

    // A cell's line `y` (0 .. cell height), on the cell's fill.
    let cell_line = |i: i64, y: f64| -> String {
        let k = &pl.kids[i as usize];
        let fill = if is_sel(i) { sel_fill } else { fill_rgb };
        let on = fill.map(bg_esc).unwrap_or_default();
        let off = if fill.is_some() {
            restore.clone()
        } else {
            String::new()
        };
        let top = match v_align {
            "end" => ch - k.h,
            "center" => ((ch - k.h) / 2.0).floor(),
            _ => 0.0,
        };
        let left = match h_align {
            "end" => cw - k.w,
            "center" => ((cw - k.w) / 2.0).floor(),
            _ => 0.0,
        };
        let body = if y >= top && y < top + k.h {
            line_at(&drawn[i as usize], y - top)
        } else {
            blank(k.w)
        };
        format!("{on}{}{body}{}{off}", blank(left), blank(cw - k.w - left))
    };
    let mut out = Vec::new();
    let (Some(plain), true) = (plain.clone(), gp.lined) else {
        for row in 0..rn {
            for yi in 0..count(ch) {
                let mut s = String::new();
                for col in 0..c {
                    let at = cell_at(row, col);
                    s += &if at >= 0 {
                        cell_line(at, yi as f64)
                    } else {
                        blank(cw)
                    };
                }
                out.push(s + &blank(w - c as f64 * cw));
            }
        }
        return Ok(block(out, w, h));
    };
    let picked = picked.unwrap_or_default();
    let get = |set: &[String], i: usize| set.get(i).cloned().unwrap_or_else(|| "undefined".into());
    // Every piece of line belongs to the cells on its sides.
    let h_seg = |y: i64, col: i64| [cell_at(y - 1, col), cell_at(y, col)];
    let v_seg = |row: i64, x: i64| [cell_at(row, x - 1), cell_at(row, x)];
    let exists = |cells: [i64; 2]| cells.iter().any(|&i| i >= 0);
    let selected_seg = |cells: [i64; 2]| cells.iter().any(|&i| is_sel(i));
    let seg = |cells: [i64; 2], idx: usize| {
        if selected_seg(cells) {
            format!("{pick_ink}{}", get(&picked, idx))
        } else {
            format!("{line_ink}{}", get(&plain, idx))
        }
    };
    let joint = |y: i64, x: i64| -> String {
        let arms = Arms {
            up: y > 0 && exists(v_seg(y - 1, x)),
            down: y < rn && exists(v_seg(y, x)),
            left: x > 0 && exists(h_seg(y, x - 1)),
            right: x < c && exists(h_seg(y, x)),
        };
        let sels = Arms {
            up: arms.up && selected_seg(v_seg(y - 1, x)),
            down: arms.down && selected_seg(v_seg(y, x)),
            left: arms.left && selected_seg(h_seg(y, x - 1)),
            right: arms.right && selected_seg(h_seg(y, x)),
        };
        if sels.up || sels.down || sels.left || sels.right {
            return format!("{pick_ink}{}", joint_char(&picked, sels));
        }
        if arms.up || arms.down || arms.left || arms.right {
            format!("{line_ink}{}", joint_char(&plain, arms))
        } else {
            " ".into()
        }
    };
    let used = c as f64 * cw + c as f64 + 1.0;
    let mut y = 0;
    while y <= rn {
        let mut s = String::new();
        for x in 0..c {
            s += &joint(y, x);
            s += &if exists(h_seg(y, x)) {
                if selected_seg(h_seg(y, x)) {
                    format!("{pick_ink}{}", repeat(&get(&picked, 1), cw)?)
                } else {
                    format!("{line_ink}{}", repeat(&get(&plain, 1), cw)?)
                }
            } else {
                blank(cw)
            };
        }
        out.push(format!("{s}{}{RESET_FG}{}", joint(y, c), blank(w - used)));
        if y == rn {
            break;
        }
        for cy in 0..count(ch) {
            let mut t = String::new();
            for x in 0..c {
                let vs = v_seg(y, x);
                t += &if exists(vs) {
                    seg(vs, 4) + RESET_FG
                } else {
                    " ".into()
                };
                let at = cell_at(y, x);
                t += &if at >= 0 {
                    cell_line(at, cy as f64)
                } else {
                    blank(cw)
                };
            }
            let last = v_seg(y, c);
            out.push(format!(
                "{t}{}{}",
                if exists(last) {
                    seg(last, 4) + RESET_FG
                } else {
                    " ".into()
                },
                blank(w - used)
            ));
        }
        y += 1;
    }
    Ok(block(out, w, h))
}
