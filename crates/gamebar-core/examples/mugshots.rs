//! Shows the mugshots of the tests at some heights, and how long they take.
//!
//! `mugshots [file.html]`: with a file, draws them there with the sets that nearly every terminal
//! has and with all of them.

use std::fmt::Write;
use std::hint::black_box;
use std::time::Instant;

use gamebar_core::cells::Rgb;
use gamebar_core::glyph_sets::GlyphSets;
use gamebar_core::raster::decode::{HEADER, header};
use gamebar_core::raster::pick::Picker;
use gamebar_core::raster::shapes::shape;
use gamebar_core::raster::tile::{Job, Tile, convert, fit};

const ROWS: [usize; 3] = [3, 5, 16];
const PLAIN: &str = "half,eighths";
const ALL: &str = "half,eighths,quadrant,sextant,wedge,octant";

fn tile(file: &[u8], rows: usize) -> Tile {
    let head = header(file).unwrap();
    let canvas = (head.width, head.height);
    let job = Job {
        path: String::new(),
        sheet: None,
        canvas,
        cells: fit(canvas, (200, rows)),
    };
    convert(file, &job).unwrap()
}

/// Draws the shapes themselves, as no font has all of them.
fn draw(tile: &Tile, picker: &mut Picker, scale: usize, out: &mut String) {
    let (columns, rows) = tile.size();
    let _ = write!(
        out,
        "<svg width={} height={} viewBox='0 0 {} {}' shape-rendering=crispEdges>",
        columns * 8 * scale,
        rows * 16 * scale,
        columns * 8,
        rows * 16
    );
    for (x, y) in (0..rows).flat_map(|y| (0..columns).map(move |x| (x, y))) {
        let is = picker.pick(&tile[[x, y]], None);
        let mut rect = |[r, g, b]: Rgb, (at, down): (usize, usize), (width, height)| {
            let (x, y) = (x * 8 + at, y * 16 + down * 2);
            let _ = write!(
                out,
                "<rect x={x} y={y} width={width} height={height} fill='rgb({r},{g},{b})'/>"
            );
        };
        if let Some(color) = is.background {
            rect(color, (0, 0), (8, 16));
        }
        if let (Some(color), Some(mask)) = (is.color, shape(&is.glyph.to_string())) {
            for part in (0..64).filter(|part| mask >> part & 1 == 1) {
                rect(color, (part % 8, part / 8), (1, 2));
            }
        }
    }
    out.push_str("</svg>");
}

fn main() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/mugshot");
    let mut paths: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|f| f.unwrap().path())
        .collect();
    paths.sort();
    let start = Instant::now();
    for path in &paths {
        let mut head = [0; HEADER];
        std::io::Read::read_exact(&mut std::fs::File::open(path).unwrap(), &mut head).unwrap();
        black_box(header(&head).unwrap());
    }
    println!("{} headers: {:?}", paths.len(), start.elapsed());
    let files: Vec<_> = paths.iter().map(|p| std::fs::read(p).unwrap()).collect();
    for rows in ROWS {
        let start = Instant::now();
        let tiles: Vec<_> = files.iter().map(|file| tile(file, rows)).collect();
        let converted = start.elapsed() / files.len() as u32;
        for (name, sets) in [("plain", PLAIN), ("all sets", ALL)] {
            let mut picker = Picker::default();
            picker.use_sets(GlyphSets::named(sets).unwrap_or_default());
            let mut pass = |tile: &Tile| {
                let start = Instant::now();
                for cell in 0..tile.size().0 * tile.size().1 {
                    let (x, y) = (cell % tile.size().0, cell / tile.size().0);
                    black_box(picker.pick(&tile[[x, y]], None));
                }
                start.elapsed()
            };
            let first = tiles.iter().map(&mut pass).max().unwrap();
            let again = (0..9).map(|_| pass(tiles.last().unwrap())).min().unwrap();
            let (columns, rows) = tiles[0].size();
            println!(
                "{columns} x {rows}, {name}: conversion {converted:?}, picking at most {first:?}, \
                 again {again:?}"
            );
        }
    }
    let Some(out) = std::env::args().nth(1) else {
        return;
    };
    let mut html = String::from(
        "<!DOCTYPE html><meta charset=utf-8><style>body{background:#101010;color:#ccc;font:14px \
         sans-serif}svg{margin:0 20px 12px 0}</style>",
    );
    for (name, sets) in [
        ("What nearly every terminal has", PLAIN),
        ("All block sets", ALL),
    ] {
        let _ = write!(html, "<h2>{name}</h2>");
        let mut picker = Picker::default();
        picker.use_sets(GlyphSets::named(sets).unwrap_or_default());
        for rows in ROWS {
            html.push_str("<div>");
            for (path, file) in paths.iter().zip(&files) {
                let name = path.file_stem().unwrap().to_string_lossy();
                if [
                    "STFST01", "STFST21", "STFST41", "STFOUCH2", "STFEVL0", "STFGOD0", "STFDEAD0",
                ]
                .contains(&&*name)
                {
                    let scale = if rows < 16 { 2 } else { 1 };
                    draw(&tile(file, rows), &mut picker, scale, &mut html);
                }
            }
            html.push_str("</div>");
        }
    }
    std::fs::write(out, html).unwrap();
}
