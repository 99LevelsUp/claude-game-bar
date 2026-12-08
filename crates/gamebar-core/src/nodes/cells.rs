//! A drawn line as terminal cells, for the one place that lays drawings over each other: `layers`.
//! Parsing keeps the glyph, its colours and boldness; hyperlinks are dropped.
//!
//! A cell: its glyph, foreground and background ("r;g;b" strings, or None for the terminal's own or
//! the surface the line was drawn on), boldness, whether it is a wide glyph, and whether it is the
//! second column of one.

use crate::text::vlen;

#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub ch: String,
    pub fg: Option<String>,
    pub bg: Option<String>,
    pub bold: bool,
    pub wide: bool,
    pub cont: bool,
}

/// An OSC 8 sequence at `i`: `ESC ] 8 ; [^BEL ESC]* (ESC \ | BEL)`; its end.
fn osc_at(c: &[char], i: usize) -> Option<usize> {
    if c.get(i) != Some(&'\x1b')
        || c.get(i + 1) != Some(&']')
        || c.get(i + 2) != Some(&'8')
        || c.get(i + 3) != Some(&';')
    {
        return None;
    }
    let mut j = i + 4;
    while j < c.len() && c[j] != '\x07' && c[j] != '\x1b' {
        j += 1;
    }
    if c.get(j) == Some(&'\x07') {
        return Some(j + 1);
    }
    if c.get(j) == Some(&'\x1b') && c.get(j + 1) == Some(&'\\') {
        return Some(j + 2);
    }
    None
}

/// An SGR sequence at `i`: `ESC [ [0-9;]* m`; its parameters and end.
fn sgr_at(c: &[char], i: usize) -> Option<(String, usize)> {
    if c.get(i) != Some(&'\x1b') || c.get(i + 1) != Some(&'[') {
        return None;
    }
    let mut j = i + 2;
    while j < c.len() && (c[j].is_ascii_digit() || c[j] == ';') {
        j += 1;
    }
    if c.get(j) == Some(&'m') {
        Some((c[i + 2..j].iter().collect(), j + 1))
    } else {
        None
    }
}

/// `Number(part)` of an SGR parameter: digits only, so a number, or 0 when empty.
fn sgr_number(s: &str) -> f64 {
    if s.is_empty() {
        0.0
    } else {
        s.parse::<f64>().unwrap_or(f64::NAN)
    }
}

pub fn parse_cells(line: &str, surface_key: Option<&str>) -> Vec<Cell> {
    let c: Vec<char> = line.chars().collect();
    let mut cells = Vec::new();
    let (mut fg, mut bg, mut bold): (Option<String>, Option<String>, bool) = (None, None, false);
    let mut i = 0;
    while i < c.len() {
        if let Some(end) = osc_at(&c, i) {
            i = end;
            continue;
        }
        if let Some((params, end)) = sgr_at(&c, i) {
            let parts: Vec<f64> = if params.is_empty() {
                vec![0.0]
            } else {
                params.split(';').map(sgr_number).collect()
            };
            let mut j = 0;
            while j < parts.len() {
                let p = parts[j];
                if p == 0.0 {
                    fg = None;
                    bg = None;
                    bold = false;
                } else if p == 1.0 {
                    bold = true;
                } else if p == 22.0 {
                    bold = false;
                } else if p == 39.0 {
                    fg = None;
                } else if p == 49.0 {
                    bg = None;
                } else if (p == 38.0 || p == 48.0) && parts.get(j + 1) == Some(&2.0) {
                    let v = parts
                        .iter()
                        .skip(j + 2)
                        .take(3)
                        .map(|x| crate::js::num_to_string(*x))
                        .collect::<Vec<_>>()
                        .join(";");
                    if p == 38.0 {
                        fg = Some(v);
                    } else {
                        bg = if Some(v.as_str()) == surface_key {
                            None
                        } else {
                            Some(v)
                        };
                    }
                    j += 4;
                }
                j += 1;
            }
            i = end;
            continue;
        }
        let ch = c[i].to_string();
        i += 1;
        let wide = vlen(&ch) == 2;
        cells.push(Cell {
            ch,
            fg: fg.clone(),
            bg: bg.clone(),
            bold,
            wide,
            cont: false,
        });
        if wide {
            cells.push(Cell {
                ch: String::new(),
                fg: fg.clone(),
                bg: bg.clone(),
                bold,
                wide: false,
                cont: true,
            });
        }
    }
    cells
}

/// Cells back to a line, ending with the surface's background set again (`restore`).
pub fn serialize_cells(cells: &[Cell], restore: &str) -> String {
    let mut s = String::new();
    let (mut fg, mut bg, mut bold): (Option<&str>, Option<&str>, bool) = (None, None, false);
    for c in cells {
        if c.cont {
            continue;
        }
        if c.bold != bold {
            s.push_str(if c.bold { "\x1b[1m" } else { "\x1b[22m" });
            bold = c.bold;
        }
        if c.fg.as_deref() != fg {
            match c.fg.as_deref() {
                Some(f) if !f.is_empty() => s.push_str(&format!("\x1b[38;2;{f}m")),
                _ => s.push_str("\x1b[39m"),
            }
            fg = c.fg.as_deref();
        }
        if c.bg.as_deref() != bg {
            match c.bg.as_deref() {
                Some(b) if !b.is_empty() => s.push_str(&format!("\x1b[48;2;{b}m")),
                _ => s.push_str(restore),
            }
            bg = c.bg.as_deref();
        }
        s.push_str(&c.ch);
    }
    if bold {
        s.push_str("\x1b[22m");
    }
    if fg.is_some_and(|f| !f.is_empty()) {
        s.push_str("\x1b[39m");
    }
    if bg.is_some_and(|b| !b.is_empty()) {
        s.push_str(restore);
    }
    s
}

fn truthy_bg(bg: &Option<String>) -> bool {
    bg.as_deref().is_some_and(|b| !b.is_empty())
}

/// Lays `upper` over `lower` at column `x`: a glyph replaces the glyph under it and keeps the
/// background under it unless it has its own; a blank without a background of its own lets the
/// lower cell show through.
pub fn overlay(lower: &mut [Cell], upper: &[Cell], x: f64) {
    for (j, c) in upper.iter().enumerate() {
        let at = x + j as f64;
        if at < 0.0 || at >= lower.len() as f64 {
            continue;
        }
        let at = at as usize;
        let under = lower[at].clone();
        if c.cont {
            let prev_wide = at >= 1 && lower[at - 1].wide;
            let up_prev = if j >= 1 { upper.get(j - 1) } else { None };
            if prev_wide && up_prev.is_some_and(|u| u.ch != " " || truthy_bg(&u.bg)) {
                let mut n = c.clone();
                if n.bg.is_none() {
                    n.bg = under.bg.clone();
                }
                lower[at] = n;
            }
            continue;
        }
        if c.ch == " " && !truthy_bg(&c.bg) {
            continue;
        }
        // A wide glyph cut in half by the cell laid over it leaves a blank.
        if under.cont && at >= 1 {
            lower[at - 1].ch = " ".into();
            lower[at - 1].wide = false;
        }
        if under.wide && at + 1 < lower.len() && !c.wide {
            lower[at + 1].ch = " ".into();
            lower[at + 1].cont = false;
        }
        let mut n = c.clone();
        if n.bg.is_none() {
            n.bg = under.bg.clone();
        }
        lower[at] = n;
    }
}
