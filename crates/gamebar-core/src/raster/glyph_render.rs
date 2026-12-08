//! The converter from pixels to coloured glyph cells: an RGBA image becomes rows of
//! `[char, fg, bg]` cells (fg/bg an `[r, g, b]`, or None where the area is transparent and the box
//! background shows through).
//!
//! The cell grid follows chafa's size rule, so faces keep the width the layout already plans for:
//! a cell is twice as tall as it is wide, the grid fits the image's aspect at the requested rows,
//! and it never grows past the image's own pixels (rows beyond that are padded empty).
//!
//! Each cell is sampled onto an 8x8 sub-grid by bilinear interpolation of the image composited
//! over the background, as chafa scales before it picks glyphs. A sub-pixel whose interpolated
//! alpha is below 128 counts as transparent and takes the background colour.
//!
//! Picking the glyph also follows chafa: the cell is split by its two most contrasting sub-pixels
//! (on whichever of red, green, blue or alpha varies most), giving a two-colour shape; the five
//! glyphs whose masks are nearest to that shape are scored, foreground being the mean of the
//! sub-pixels under the mask and background the mean of the rest, and the one with the lowest
//! summed squared RGB error wins. Keeping to glyphs of the cell's own shape draws cleaner outlines
//! than scoring every glyph, which chases colour error with stray diagonals.

use super::asset_raster::Cell;
use super::glyphs::{GRID, glyphs_for};
use super::png::Image;
use crate::js::{js_max, math_round};

const N: usize = GRID * GRID;
const SHORTLIST: usize = 5;

/// Rows and columns an image is drawn in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FaceSize {
    pub rows: i64,
    pub cols: i64,
}

/// The rows and columns a `width` x `height` pixel image is drawn in at `rows` requested rows.
pub fn face_size(width: f64, height: f64, rows: i64) -> FaceSize {
    let drawn = (rows as f64).min((height / 2.0).ceil()).max(1.0);
    let cols = width.min(((drawn * 2.0 * width) / height).ceil()).max(1.0);
    FaceSize {
        rows: drawn as i64,
        cols: cols as i64,
    }
}

/// A converted image: its rows of cells (padded with empty rows to the asked number) and the
/// search's summed colour error.
#[derive(Clone, Debug, PartialEq)]
pub struct Converted {
    pub rows: Vec<Vec<Cell>>,
    pub error: f64,
}

/// The image composited over the background (alpha as weight), with its alpha kept:
/// `[r, g, b, a]` per pixel as floats, a in 0..255. Fails, as 3.x's Float64Array did, when the
/// buffer cannot be allocated.
fn composited(img: &Image, background: [f64; 3]) -> Result<Vec<f64>, String> {
    let len = img
        .width
        .checked_mul(img.height)
        .and_then(|n| n.checked_mul(4))
        .filter(|&len| len <= img.rgba.len())
        .ok_or("Invalid typed array length")?;
    let n = len / 4;
    let mut f = Vec::new();
    f.try_reserve_exact(len)
        .map_err(|_| "Array buffer allocation failed".to_string())?;
    f.resize(len, 0.0);
    for i in 0..n {
        let a = img.rgba[i * 4 + 3] as f64 / 255.0;
        for k in 0..3 {
            f[i * 4 + k] = img.rgba[i * 4 + k] as f64 * a + background[k] * (1.0 - a);
        }
        f[i * 4 + 3] = img.rgba[i * 4 + 3] as f64;
    }
    Ok(f)
}

/// `img` as `rows` rows of cells at glyph `step`, transparent areas fitted against `background`.
/// Fails where 3.x threw: an unknown step, or an image with no pixels on one side only. An image
/// with none at all gives empty rows, as 3.x did.
pub fn convert_image(
    img: &Image,
    rows: i64,
    step: &str,
    background: [f64; 3],
) -> Result<Converted, String> {
    let (w, h) = (img.width, img.height);
    let all = glyphs_for(step).ok_or_else(|| format!("unknown glyph step: {step}"))?;
    let mut out: Vec<Vec<Cell>> = Vec::new();
    let mut total = 0.0;
    if w == 0 && h == 0 {
        // 3.x's column count is NaN here: one drawn row, no cells.
        out.push(Vec::new());
    } else if w == 0 || h == 0 {
        // 3.x reads outside the pixels, gets NaN everywhere and finds no glyph.
        return Err("Cannot read properties of null (reading 'mask')".into());
    } else {
        let size = face_size(w as f64, h as f64, rows);
        let comp = composited(img, background)?;
        let (wf, hf) = (w as f64, h as f64);
        let gw = (size.cols as usize * GRID) as f64;
        let gh = (size.rows as usize * GRID) as f64;
        let mut px = [0.0f64; N * 4]; // r, g, b, a per sub-pixel
        let mut clear = [0u8; N];
        let mut bits = [0u8; N];
        let mut picks = [0usize; SHORTLIST]; // shortlist keys: Hamming distance * 1024 + index

        for r in 0..size.rows as usize {
            let mut line = Vec::new();
            for c in 0..size.cols as usize {
                let (mut sr, mut sg, mut sb, mut sq) = (0.0, 0.0, 0.0, 0.0);
                for sy in 0..GRID {
                    let fy =
                        (hf - 1.0).min(0f64.max((((r * GRID + sy) as f64 + 0.5) * hf) / gh - 0.5));
                    let y0 = fy.floor() as usize;
                    let y1 = (h - 1).min(y0 + 1);
                    let ty = fy - y0 as f64;
                    for sx in 0..GRID {
                        let fx = (wf - 1.0)
                            .min(0f64.max((((c * GRID + sx) as f64 + 0.5) * wf) / gw - 0.5));
                        let x0 = fx.floor() as usize;
                        let x1 = (w - 1).min(x0 + 1);
                        let tx = fx - x0 as f64;
                        let i = sy * GRID + sx;
                        for k in 0..4 {
                            let top = comp[(y0 * w + x0) * 4 + k] * (1.0 - tx)
                                + comp[(y0 * w + x1) * 4 + k] * tx;
                            let bottom = comp[(y1 * w + x0) * 4 + k] * (1.0 - tx)
                                + comp[(y1 * w + x1) * 4 + k] * tx;
                            px[i * 4 + k] = top * (1.0 - ty) + bottom * ty;
                        }
                        clear[i] = u8::from(px[i * 4 + 3] < 128.0);
                        if clear[i] == 1 {
                            px[i * 4..i * 4 + 3].copy_from_slice(&background);
                        }
                        let (p0, p1, p2) = (px[i * 4], px[i * 4 + 1], px[i * 4 + 2]);
                        sr += p0;
                        sg += p1;
                        sb += p2;
                        sq += p0 * p0 + p1 * p1 + p2 * p2;
                    }
                }

                // The cell's two-colour shape: the most contrasting pair of sub-pixels on the
                // channel that varies most, and every sub-pixel assigned to the nearer of the two.
                let (mut lo, mut hi, mut range) = (0, 0, -1.0);
                for k in 0..4 {
                    let (mut mn, mut mx) = (0, 0);
                    for i in 1..N {
                        if px[i * 4 + k] < px[mn * 4 + k] {
                            mn = i;
                        }
                        if px[i * 4 + k] >= px[mx * 4 + k] {
                            mx = i;
                        }
                    }
                    let rk = px[mx * 4 + k] - px[mn * 4 + k];
                    if rk > range {
                        range = rk;
                        lo = mn;
                        hi = mx;
                    }
                }
                let dist = |i: usize, j: usize| {
                    let (d0, d1, d2) = (
                        px[i * 4] - px[j * 4],
                        px[i * 4 + 1] - px[j * 4 + 1],
                        px[i * 4 + 2] - px[j * 4 + 2],
                    );
                    d0 * d0 + d1 * d1 + d2 * d2
                };
                for (i, b) in bits.iter_mut().enumerate() {
                    *b = u8::from(dist(i, lo) > dist(i, hi));
                }

                // The glyphs nearest to that shape (ties keep table order), scored by colour
                // error. The shortlist stays sorted: each key (distance, then table index) is
                // unique.
                let mut picked = 0;
                for (k, g) in all.iter().enumerate() {
                    let d: usize = g
                        .mask
                        .iter()
                        .zip(bits.iter())
                        .map(|(m, b)| (m ^ b) as usize)
                        .sum();
                    let key = d * 1024 + k;
                    if picked == SHORTLIST && key >= picks[SHORTLIST - 1] {
                        continue;
                    }
                    let mut j = if picked < SHORTLIST {
                        picked += 1;
                        picked - 1
                    } else {
                        SHORTLIST - 1
                    };
                    while j > 0 && picks[j - 1] > key {
                        picks[j] = picks[j - 1];
                        j -= 1;
                    }
                    picks[j] = key;
                }

                let mut best = None;
                let mut best_err = f64::INFINITY;
                let mut best_fg = (0.0, 0.0, 0.0, 0usize);
                for &key in &picks[..picked] {
                    let cand = all[key % 1024];
                    let (mut fr, mut fg, mut fb, mut n) = (0.0, 0.0, 0.0, 0usize);
                    for (i, &m) in cand.mask.iter().enumerate() {
                        if m != 0 {
                            fr += px[i * 4];
                            fg += px[i * 4 + 1];
                            fb += px[i * 4 + 2];
                            n += 1;
                        }
                    }
                    let nb = N - n;
                    let (br, bg, bb) = (sr - fr, sg - fg, sb - fb);
                    let fg_term = if n > 0 {
                        (fr * fr + fg * fg + fb * fb) / n as f64
                    } else {
                        0.0
                    };
                    let bg_term = if nb > 0 {
                        (br * br + bg * bg + bb * bb) / nb as f64
                    } else {
                        0.0
                    };
                    let err = sq - fg_term - bg_term;
                    if err < best_err - 1e-9 {
                        best_err = err;
                        best = Some(cand);
                        best_fg = (fr, fg, fb, n);
                    }
                }
                let best = best.ok_or("Cannot read properties of null (reading 'mask')")?;
                total += js_max(0.0, best_err);

                // Colours, and no colour for a side that is all transparent.
                let (fr, fg, fb, n) = best_fg;
                let nb = N - n;
                let (mut fg_clear, mut bg_clear) = (n > 0, nb > 0);
                for (&cl, &m) in clear.iter().zip(best.mask.iter()) {
                    if cl == 1 {
                        continue;
                    }
                    if m != 0 {
                        fg_clear = false;
                    } else {
                        bg_clear = false;
                    }
                }
                let mean = |a: f64, b: f64, cc: f64, k: usize| {
                    let k = k as f64;
                    [math_round(a / k), math_round(b / k), math_round(cc / k)]
                };
                let fg_col = (n > 0 && !fg_clear).then(|| mean(fr, fg, fb, n));
                let bg_col = (nb > 0 && !bg_clear).then(|| mean(sr - fr, sg - fg, sb - fb, nb));
                line.push((best.ch.clone(), fg_col, bg_col));
            }
            out.push(line);
        }
    }
    while (out.len() as i64) < rows {
        out.push(Vec::new());
    }
    Ok(Converted {
        rows: out,
        error: total,
    })
}

#[cfg(test)]
mod tests {
    use super::super::glyphs::{STEPS, covers, glyph_by_char};
    use super::super::png::decode_png;
    use super::*;

    fn sprite(name: &str) -> Image {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../packages/doom/images/mugshot")
            .join(format!("{name}.png"));
        decode_png(&std::fs::read(p).unwrap()).unwrap()
    }

    fn convert(img: &Image, rows: i64, step: &str) -> Converted {
        convert_image(img, rows, step, [0.0; 3]).unwrap()
    }

    /// Lines, drawn lines and the widest drawn line.
    fn shape(face: &Converted) -> (usize, usize, usize) {
        let drawn: Vec<_> = face.rows.iter().filter(|r| !r.is_empty()).collect();
        let cols = drawn.iter().map(|r| r.len()).max().unwrap_or(0);
        (face.rows.len(), drawn.len(), cols)
    }

    #[test]
    fn the_size_rule_is_chafas() {
        let cases = [
            ("STFST01", 4, 4, 7),
            ("STFST01", 8, 8, 14),
            ("STFST01", 16, 15, 24),
            ("STFTL00", 16, 15, 26),
            ("STFDEAD0", 8, 8, 13),
        ];
        for (name, rows, drawn, cols) in cases {
            let s = shape(&convert(&sprite(name), rows, "octant"));
            assert_eq!(s, (rows as usize, drawn, cols), "{name} at {rows} rows");
        }
        let img = sprite("STFST01");
        let half = shape(&convert(&img, 12, "half"));
        for st in STEPS {
            assert_eq!(shape(&convert(&img, 12, st)), half, "{st}");
        }
        assert_eq!(face_size(24.0, 29.0, 16), FaceSize { rows: 15, cols: 24 });
    }

    fn rgba_image(w: usize, h: usize, fill: impl Fn(usize, usize) -> [u8; 4]) -> Image {
        let mut rgba = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                rgba[(y * w + x) * 4..(y * w + x) * 4 + 4].copy_from_slice(&fill(x, y));
            }
        }
        Image {
            width: w,
            height: h,
            rgba,
        }
    }

    /// Two cells of 6x12 pixels at one row; each draws one sextant pattern in 3x4 blocks.
    fn sextant_image(patterns: [u32; 2], fg: [u8; 3], bg: [u8; 3]) -> Image {
        rgba_image(12, 12, |x, y| {
            let cell = x / 6;
            let i = (y / 4) * 2 + (x % 6) / 3;
            let c = if patterns[cell] & (1 << i) != 0 {
                fg
            } else {
                bg
            };
            [c[0], c[1], c[2], 255]
        })
    }

    fn close(a: Option<[f64; 3]>, b: [u8; 3]) -> bool {
        a.is_some_and(|a| a.iter().zip(b).all(|(v, w)| (v - w as f64).abs() <= 40.0))
    }

    #[test]
    fn each_cell_shows_its_sextant_pattern() {
        let (red, blue) = ([200, 30, 30], [20, 40, 220]);
        // 22 and 25 are not each other's inverse (an inverse pattern is the same glyph with
        // swapped colours).
        let face = convert(&sextant_image([22, 25], red, blue), 1, "sextant");
        let shows = |cell: &Cell, i: usize| {
            let g = glyph_by_char(&cell.0).unwrap();
            let (x, y) = (((i % 2) as f64 + 0.5) / 2.0, ((i / 2) as f64 + 0.5) / 3.0);
            if covers(g, x, y) { cell.1 } else { cell.2 }
        };
        let draws = |cell: &Cell, bits: u32| {
            (0..6).all(|i| {
                close(
                    shows(cell, i),
                    if bits & (1 << i) != 0 { red } else { blue },
                )
            })
        };
        assert!(draws(&face.rows[0][0], 22) && draws(&face.rows[0][1], 25));
    }

    #[test]
    fn uniform_and_transparent_cells() {
        let face = convert(&rgba_image(2, 4, |_, _| [10, 200, 90, 255]), 1, "octant");
        let (ch, fg, bg) = &face.rows[0][0];
        let colour = if ch == " " { *bg } else { *fg };
        assert!(ch == " " || ch == "█");
        assert_eq!(colour, Some([10.0, 200.0, 90.0]));

        let clear = &convert(&rgba_image(2, 4, |_, _| [0; 4]), 1, "octant").rows[0][0];
        assert_eq!((clear.1, clear.2), (None, None));

        let img = rgba_image(2, 4, |x, _| if x == 0 { [0; 4] } else { [220, 0, 0, 255] });
        let half = &convert(&img, 1, "half").rows[0][0];
        let sides = [half.1, half.2];
        assert!("▌▐".contains(half.0.as_str()));
        assert!(sides.iter().any(|c| c.is_none()));
        assert!(
            sides
                .iter()
                .flatten()
                .any(|c| c[0] > 150.0 && c[1] < 30.0 && c[2] < 30.0)
        );
    }

    #[test]
    fn a_richer_step_never_errs_more() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../packages/doom/images/mugshot");
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| {
                let n = e.unwrap().file_name().into_string().unwrap();
                n.strip_suffix(".png").map(String::from)
            })
            .collect();
        names.sort();
        let imgs: Vec<Image> = names.iter().map(|n| sprite(n)).collect();
        let errs: Vec<f64> = STEPS
            .iter()
            .map(|st| imgs.iter().map(|img| convert(img, 10, st).error).sum())
            .collect();
        assert!(errs.windows(2).all(|w| w[1] <= w[0]), "{errs:?}");
        assert_eq!(convert(&imgs[0], 9, "wedge"), convert(&imgs[0], 9, "wedge"));
    }

    #[test]
    fn empty_images_and_unknown_steps() {
        let none = Image {
            width: 0,
            height: 0,
            rgba: Vec::new(),
        };
        let face = convert(&none, 3, "octant");
        assert_eq!(face.rows, vec![Vec::<Cell>::new(); 3]);
        let flat = Image {
            width: 3,
            height: 0,
            rgba: Vec::new(),
        };
        assert!(convert_image(&flat, 3, "octant", [0.0; 3]).is_err());
        // An image whose size overflows the composite's buffer is refused, not a crash.
        let vast = Image {
            width: usize::MAX / 2,
            height: 3,
            rgba: Vec::new(),
        };
        assert!(convert_image(&vast, 3, "octant", [0.0; 3]).is_err());
        assert!(convert_image(&sprite("STFST01"), 3, "huge", [0.0; 3]).is_err());
    }
}
