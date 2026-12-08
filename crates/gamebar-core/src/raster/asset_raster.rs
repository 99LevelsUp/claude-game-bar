//! Images as rows of glyph cells, with a per-image cache on disk.
//!
//! An image asset (a transparent PNG) becomes rows of `[char, fg, bg]` cells (fg/bg an
//! `[r, g, b]`, or None where the image is transparent) at the asked height and glyph step, by
//! the built-in converter. Drawing an image never starts a process.
//!
//! Images are known by their file path, size and modification time, so same-named images of two
//! games never share an entry, and an image that is rewritten or arrives while the bar runs is
//! drawn from its new content on the next render. Images that cannot be read draw nothing: the
//! caller falls back to its default.
//!
//! 3.x also kept converted images, decoded images and frame canvases in memory between renders
//! of one process, except while a render was recorded or replayed. Here every render works as a
//! recorded one did: the disk cache is read on every call and nothing is kept in memory, so the
//! reads and writes are those of a new process.

use std::borrow::Cow;
use std::sync::OnceLock;

use sha1::{Digest, Sha1};

use super::glyph_render::convert_image;
use super::png::{Image, MAX_SIDE, alloc, decode_png};
use crate::ansi::{RESET, sgr_bg, sgr_fg};
use crate::dirs::{FACES_PREFIX, runtime_dir, write_atomic};
use crate::host::{Host, observe};
use crate::js::{Obj, Value, hex_lower, json_parse, json_stringify, math_round, num_to_string};

/// One drawn cell: its glyph, foreground and background (None where transparent).
pub type Cell = (String, Option<[f64; 3]>, Option<[f64; 3]>);

/// A size in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Canvas {
    pub width: f64,
    pub height: f64,
}

/// What a raster line is drawn on: a colour, or the terminal's own background ("term-bg").
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Background {
    TermBg,
    Rgb([f64; 3]),
}

/// An image's stamp: its size and modification time, or Null when it is not a file.
fn stamp_of<H: Host + ?Sized>(host: &mut H, file: &str) -> Value {
    match host.stat(file) {
        Ok(st) if !st.is_dir => Value::Str(format!(
            "{}@{}",
            st.size,
            num_to_string(math_round(st.mtime_ms))
        )),
        _ => Value::Null,
    }
}

/// The converter's identity, which names the disk cache: a changed converter never reads images
/// an older one drew. 3.x hashed the size and time of its converter's source files; this
/// converter hashes the source of the code that draws the cells, compiled into the binary, so any
/// change to it names a new cache.
fn converter_stamp() -> String {
    static STAMP: OnceLock<String> = OnceLock::new();
    STAMP
        .get_or_init(|| {
            let parts = [
                include_str!("glyphs.rs"),
                include_str!("glyph_render.rs"),
                include_str!("png.rs"),
            ];
            let digest = Sha1::digest(parts.join("|").as_bytes());
            hex_lower(&digest)[..12].to_string()
        })
        .clone()
}

/// The disk cache's entries, or none when the file is missing, unreadable or not an object.
fn read_disk<H: Host + ?Sized>(host: &mut H, file: &str) -> Obj {
    match host.read_text(file).map(|t| json_parse(&t)) {
        Ok(Ok(Value::Obj(o))) => o,
        _ => Obj::new(),
    }
}

/// Converted images are kept on disk so a one-shot status line (a new process every tick)
/// converts each image once instead of on every tick. The file name carries the converter's
/// stamp, a recorded read, so a replay in another checkout names the same file. It is only a
/// cache: a missing, unreadable or lost-in-a-race file just means converting again.
fn face_cache<H: Host + ?Sized>(host: &mut H) -> Option<(String, Obj)> {
    let stamp = observe(host, "faces.converter", |_| {
        Ok(Value::Str(converter_stamp()))
    })
    .ok()?;
    let dir = runtime_dir(host);
    let name = format!("{FACES_PREFIX}{}.json", stamp.to_js_string());
    let file = host.paths().join(&[&dir, &name]);
    let disk = read_disk(host, &file);
    Some((file, disk))
}

/// Caches an older converter wrote are never read again. Each time this one writes its own, the
/// ones untouched for a day are removed. Not every other one: a second installation uses its own
/// file at the same time, and the two would keep deleting each other's.
const STALE_CACHE_MS: f64 = 24.0 * 3600.0 * 1000.0;

fn is_cache_file(name: &str) -> bool {
    name.strip_prefix(FACES_PREFIX)
        .and_then(|r| r.strip_suffix(".json"))
        .is_some_and(|h| h.len() == 12 && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

fn drop_stale_caches<H: Host + ?Sized>(host: &mut H, own_file: &str) {
    let dir = host.paths().dirname(own_file);
    let own = host.paths().basename(own_file);
    let Ok(entries) = host.read_dir(&dir) else {
        return;
    };
    // The wall clock (not the render's time), asked for only when there is a file to judge.
    let mut cutoff = None;
    for e in entries {
        if e.name == own || !is_cache_file(&e.name) {
            continue;
        }
        let file = host.paths().join(&[&dir, &e.name]);
        let Ok(st) = host.stat(&file) else {
            continue; // gone already
        };
        let cut = match cutoff {
            Some(c) => c,
            None => match host.live("clock.wall", &Value::Null).map(|v| v.as_num()) {
                Ok(Some(now)) => *cutoff.insert(now - STALE_CACHE_MS),
                _ => return,
            },
        };
        if st.mtime_ms < cut && !st.is_dir {
            let _ = host.remove(&file); // gone already, or not ours to remove
        }
    }
}

/// `img` on a transparent canvas of `canvas` pixels, centred across and standing on its bottom
/// edge, so every frame of an animation drawn on the same canvas keeps one scale and one place.
/// An image as large as the canvas, or larger, is drawn as it is. None when the canvas has more
/// than [`MAX_SIDE`] pixels on a side or cannot be allocated: the image is then as unreadable as
/// a broken one.
pub fn on_canvas(img: &Image, canvas: Option<Canvas>) -> Option<Cow<'_, Image>> {
    let Some(canvas) = canvas else {
        return Some(Cow::Borrowed(img));
    };
    if canvas.width <= img.width as f64 && canvas.height <= img.height as f64 {
        return Some(Cow::Borrowed(img));
    }
    let w = (canvas.width as usize).max(img.width);
    let h = (canvas.height as usize).max(img.height);
    if w > MAX_SIDE || h > MAX_SIDE {
        return None;
    }
    let mut rgba = alloc(Some(w * h * 4)).ok()?;
    let (ox, oy) = ((w - img.width) / 2, h - img.height);
    let row = img.width * 4;
    for y in 0..img.height {
        let at = ((oy + y) * w + ox) * 4;
        rgba[at..at + row].copy_from_slice(&img.rgba[y * row..(y + 1) * row]);
    }
    Some(Cow::Owned(Image {
        width: w,
        height: h,
        rgba,
    }))
}

fn colour_value(c: Option<[f64; 3]>) -> Value {
    match c {
        Some(c) => Value::Arr(c.iter().map(|&n| Value::Num(n)).collect()),
        None => Value::Null,
    }
}

fn cells_value(rows: &[Vec<Cell>]) -> Value {
    Value::Arr(
        rows.iter()
            .map(|row| {
                Value::Arr(
                    row.iter()
                        .map(|(ch, fg, bg)| {
                            Value::Arr(vec![
                                Value::str(ch.clone()),
                                colour_value(*fg),
                                colour_value(*bg),
                            ])
                        })
                        .collect(),
                )
            })
            .collect(),
    )
}

/// Cells read back from the disk cache. 3.x used whatever the file held; here a row that is not
/// a list is empty and a colour that is not three numbers is none.
fn cells_of(rows: &[Value]) -> Vec<Vec<Cell>> {
    let colour = |v: &Value| -> Option<[f64; 3]> {
        let a = v.as_arr()?;
        match a.as_slice() {
            [r, g, b] => Some([r.as_num()?, g.as_num()?, b.as_num()?]),
            _ => None,
        }
    };
    rows.iter()
        .map(|row| {
            row.as_arr()
                .map(|cells| {
                    cells
                        .iter()
                        .map(|c| (c.idx(0).to_js_string(), colour(c.idx(1)), colour(c.idx(2))))
                        .collect()
                })
                .unwrap_or_default()
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn convert<H: Host + ?Sized>(
    host: &mut H,
    file: &str,
    stamp: &str,
    key: &str,
    rows: i64,
    step: &str,
    background: [f64; 3],
    canvas: Option<Canvas>,
) -> Option<Vec<Vec<Cell>>> {
    let (cache_file, mut disk) = face_cache(host)?;
    let own = format!("{file}|{stamp}|");
    let entry = format!("{own}{key}");
    if let Some(Value::Arr(cells)) = disk.get(&entry) {
        return Some(cells_of(cells));
    }
    let image = decode_png(&host.read(file).ok()?).ok()?;
    let image = on_canvas(&image, canvas)?;
    let cells = convert_image(&image, rows, step, background).ok()?.rows;
    // The file's entries from an earlier version of it are never read again.
    let prefix = format!("{file}|");
    let old: Vec<String> = disk
        .keys()
        .into_iter()
        .filter(|k| k.starts_with(&prefix) && !k.starts_with(&own))
        .cloned()
        .collect();
    for k in old {
        disk.remove(&k);
    }
    disk.set(entry, cells_value(&cells));
    if let Some(text) = json_stringify(&Value::Obj(disk), "") {
        let _ = write_atomic(host, &cache_file, &text); // a cache that cannot be written is skipped
    }
    drop_stale_caches(host, &cache_file);
    Some(cells)
}

/// The image at `file` as `rows` rows of cells at glyph `step`, transparent areas fitted against
/// `background`, or None when the file is missing or not an image. With a `canvas` (see
/// [`frame_canvas`]) the image is drawn on it ([`on_canvas`]), so frames of different sizes come
/// out at one scale and one size in cells.
pub fn rasterize<H: Host + ?Sized>(
    host: &mut H,
    file: &str,
    rows: i64,
    step: &str,
    background: [f64; 3],
    canvas: Option<Canvas>,
) -> Option<Vec<Vec<Cell>>> {
    // The stamp is a recorded read: its time is the checkout's.
    let stamp = observe(host, "image.stamp", |h| Ok(stamp_of(h, file))).ok()?;
    if !stamp.truthy() {
        return None;
    }
    let bg: Vec<String> = background.iter().map(|&n| num_to_string(n)).collect();
    let mut key = format!("{rows}@{step}@{}", bg.join(","));
    if let Some(c) = canvas {
        key += &format!("@{}x{}", num_to_string(c.width), num_to_string(c.height));
    }
    convert(
        host,
        file,
        &stamp.to_js_string(),
        &key,
        rows,
        step,
        background,
        canvas,
    )
}

const PNG_SIGNATURE: [u8; 8] = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];

/// The size in pixels of the PNG at `file`, from its header alone, or None when it is not a PNG.
pub fn image_size<H: Host + ?Sized>(host: &mut H, file: &str) -> Option<Canvas> {
    let bytes = host.read(file).ok()?;
    let head = bytes.get(..24)?;
    if head[..8] != PNG_SIGNATURE || &head[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes([head[16], head[17], head[18], head[19]]);
    let height = u32::from_be_bytes([head[20], head[21], head[22], head[23]]);
    (width > 0 && height > 0).then_some(Canvas {
        width: width as f64,
        height: height as f64,
    })
}

/// The canvas of a folder of frames: the width of its widest PNG and the height of its tallest,
/// in pixels, or None when the folder holds none.
pub fn frame_canvas<H: Host + ?Sized>(host: &mut H, dir: &str) -> Option<Canvas> {
    host.stat(dir).ok()?;
    let entries = host.read_dir(dir).ok()?;
    let mut canvas: Option<Canvas> = None;
    for e in entries {
        if !e.name.to_lowercase().ends_with(".png") {
            continue;
        }
        let file = host.paths().join(&[dir, &e.name]);
        let Some(s) = image_size(host, &file) else {
            continue;
        };
        canvas = Some(match canvas {
            Some(c) => Canvas {
                width: c.width.max(s.width),
                height: c.height.max(s.height),
            },
            None => s,
        });
    }
    canvas
}

/// One cell over the background: a colour, or the terminal's own, which a transparent
/// foreground can only show through reverse video.
fn emit_cell(
    ch: &str,
    efg: Option<[f64; 3]>,
    ebg: Option<[f64; 3]>,
    background: Background,
) -> String {
    match background {
        Background::Rgb(b) => {
            format!(
                "\x1b[27m{}{}{ch}",
                sgr_fg(efg.unwrap_or(b)),
                sgr_bg(ebg.unwrap_or(b))
            )
        }
        Background::TermBg => match (efg, ebg) {
            (None, None) => format!("\x1b[27m\x1b[39m\x1b[49m{ch}"),
            (None, Some(bg)) => format!("\x1b[7m{}\x1b[49m{ch}", sgr_fg(bg)),
            (Some(fg), None) => format!("\x1b[27m{}\x1b[49m{ch}", sgr_fg(fg)),
            (Some(fg), Some(bg)) => format!("\x1b[27m{}{}{ch}", sgr_fg(fg), sgr_bg(bg)),
        },
    }
}

fn bg_of(background: Background) -> String {
    match background {
        Background::TermBg => "\x1b[49m".into(),
        Background::Rgb(b) => sgr_bg(b),
    }
}

/// One row of cells centred in exactly `width` columns on `background`, ending with the
/// attributes reset.
pub fn raster_line(cells: &[Cell], width: i64, background: Background) -> String {
    let shown = &cells[..cells.len().min(width.max(0) as usize)];
    let room = (width - shown.len() as i64).max(0) as usize;
    let left = room / 2;
    let mut s = bg_of(background) + &" ".repeat(left);
    for (ch, efg, ebg) in shown {
        s += &emit_cell(ch, *efg, *ebg, background);
    }
    s + RESET + &bg_of(background) + &" ".repeat(room - left) + RESET
}

#[cfg(test)]
mod tests {
    use super::super::test_host::MemHost;
    use super::*;
    use crate::path::Platform;
    use crate::text::strip_ansi;

    const DAY: f64 = 24.0 * 3600.0 * 1000.0;
    const NOW: f64 = 1_800_000_000_000.0;

    fn sprites() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/doom/images/mugshot")
    }

    fn sprite(name: &str) -> Vec<u8> {
        std::fs::read(sprites().join(name)).unwrap()
    }

    /// A host whose runtime directory is `/sb`, holding an old and a recent foreign cache.
    fn sandbox() -> MemHost {
        let mut h = MemHost::new();
        h.set_env("GAMEBAR_RUNTIME_DIR", "/sb");
        h.clock = Some(NOW);
        h.write_time = NOW;
        h.mkdir("/sb");
        h.put_at(
            "/sb/gamebar_faces_000000000000.json",
            b"{}",
            NOW - 2.0 * DAY,
        );
        h.put_at("/sb/gamebar_faces_111111111111.json", b"{}", NOW - 1000.0);
        h
    }

    const BLACK: [f64; 3] = [0.0; 3];

    #[test]
    fn images_are_cached_by_path_size_and_time() {
        let mut h = sandbox();
        let (a, b) = ("/sb/game-a/STFST01.png", "/sb/game-b/STFST01.png");
        h.put_at(a, &sprite("STFST01.png"), 1000.0);
        h.put_at(b, &sprite("STFDEAD0.png"), 1000.0);

        let ca = rasterize(&mut h, a, 8, "octant", BLACK, None).unwrap();
        let cb = rasterize(&mut h, b, 8, "octant", BLACK, None).unwrap();
        assert!(ca.len() == 8 && ca.iter().all(|r| !r.is_empty()));
        let writes = h.writes;
        assert_eq!(rasterize(&mut h, a, 8, "octant", BLACK, None).unwrap(), ca);
        assert_eq!(
            h.writes, writes,
            "an image drawn once is served from the cache"
        );
        assert_ne!(ca, cb, "same-named images in two folders are cached apart");

        // B rewritten with A's picture and a later time.
        h.put_at(b, &sprite("STFST01.png"), 61_000.0);
        let cb2 = rasterize(&mut h, b, 8, "octant", BLACK, None).unwrap();
        assert!(
            cb2 == ca && cb2 != cb,
            "a rewritten image is drawn from its new content"
        );
        assert_eq!(rasterize(&mut h, a, 8, "octant", BLACK, None).unwrap(), ca);

        assert!(rasterize(&mut h, "/sb/game-a/NOSUCH.png", 4, "octant", BLACK, None).is_none());
        h.put("/sb/game-a/broken.png", b"not a png");
        assert!(rasterize(&mut h, "/sb/game-a/broken.png", 4, "octant", BLACK, None).is_none());
        let half = rasterize(&mut h, a, 8, "half", BLACK, None).unwrap();
        assert!(
            half != ca
                && half
                    .iter()
                    .flatten()
                    .all(|c| " █▀▄▌▐".contains(c.0.as_str()))
        );

        // The disk cache.
        let own: Vec<String> = h
            .file_names()
            .into_iter()
            .filter(|n| {
                n.starts_with("/sb/gamebar_faces_")
                    && !n.ends_with("000000000000.json")
                    && !n.ends_with("111111111111.json")
            })
            .collect();
        assert_eq!(
            own.len(),
            1,
            "converted images are written to one cache file"
        );
        assert!(
            h.get("/sb/gamebar_faces_000000000000.json").is_none(),
            "a day-old cache is removed"
        );
        assert!(
            h.get("/sb/gamebar_faces_111111111111.json").is_some(),
            "a recent one is kept"
        );
        let cache = own[0].clone();
        let stored =
            json_parse(&String::from_utf8(h.get(&cache).unwrap().clone()).unwrap()).unwrap();
        let stored = stored.as_obj().unwrap().clone();
        let keys_of = |f: &str| -> Vec<String> {
            stored
                .keys()
                .into_iter()
                .filter(|k| k.starts_with(&format!("{f}|")))
                .cloned()
                .collect()
        };
        assert_eq!(
            keys_of(b).len(),
            1,
            "only the rewritten image's current version is kept"
        );
        assert_eq!(keys_of(a).len(), 2, "the other image keeps its entries");

        // An image in the disk cache is read, not converted again.
        let key = keys_of(a)
            .into_iter()
            .find(|k| k.ends_with("|8@octant@0,0,0"))
            .unwrap();
        let mut with = stored.clone();
        let sentinel = r#"[[["X",[1,2,3],null]],[],[],[],[],[],[],[]]"#;
        with.set(key, json_parse(sentinel).unwrap());
        let text = json_stringify(&Value::Obj(with), "").unwrap();
        h.put(&cache, text.as_bytes());
        let got = rasterize(&mut h, a, 8, "octant", BLACK, None).unwrap();
        assert_eq!(json_stringify(&cells_value(&got), "").unwrap(), sentinel);
        h.put(&cache, b"{not json");
        let redrawn = rasterize(&mut h, a, 8, "octant", BLACK, None).unwrap();
        assert!(
            redrawn.len() == 8 && redrawn[0][0].0 != "X",
            "an unreadable cache is ignored"
        );
    }

    #[test]
    fn reads_are_observed_in_3x_order() {
        let mut h = sandbox();
        h.put_at("/sb/a.png", &sprite("STFST01.png"), 1000.0);
        rasterize(&mut h, "/sb/a.png", 4, "octant", BLACK, None);
        rasterize(&mut h, "/sb/a.png", 4, "octant", BLACK, None);
        rasterize(&mut h, "/sb/missing.png", 4, "octant", BLACK, None);
        h.put("/sb/b.png", b"not a png");
        rasterize(&mut h, "/sb/b.png", 4, "octant", BLACK, None);
        let want = [
            "image.stamp",
            "faces.converter",
            "image.stamp",
            "faces.converter",
            "image.stamp",
            "image.stamp",
            "faces.converter",
        ];
        assert_eq!(h.observed, want);
    }

    #[test]
    fn replayed_stamps_name_the_entry_and_the_file() {
        let mut h = sandbox();
        h.put("/sb/a.png", &sprite("STFST01.png"));
        h.replay("image.stamp", Value::str("7@42"));
        h.replay("faces.converter", Value::str("abcdefabcdef"));
        let cells = rasterize(
            &mut h,
            "/sb/a.png",
            3,
            "octant",
            [1.0, 2.5, 3.0],
            Some(Canvas {
                width: 30.0,
                height: 31.0,
            }),
        );
        assert!(cells.is_some());
        let text = String::from_utf8(
            h.get("/sb/gamebar_faces_abcdefabcdef.json")
                .unwrap()
                .clone(),
        )
        .unwrap();
        assert!(
            text.starts_with(r#"{"/sb/a.png|7@42|3@octant@1,2.5,3@30x31":[["#),
            "{text}"
        );
        h.replay("image.stamp", Value::Null);
        assert!(rasterize(&mut h, "/sb/a.png", 3, "octant", BLACK, None).is_none());
    }

    #[test]
    fn no_clock_keeps_every_cache() {
        let mut h = sandbox();
        h.clock = None;
        h.put("/sb/a.png", &sprite("STFST01.png"));
        assert!(rasterize(&mut h, "/sb/a.png", 3, "octant", BLACK, None).is_some());
        assert!(h.get("/sb/gamebar_faces_000000000000.json").is_some());
    }

    #[test]
    fn a_row_is_centred_and_cut() {
        let cells: Vec<Cell> = vec![
            ("▀".into(), Some([255.0, 0.0, 0.0]), None),
            ("█".into(), Some([0.0, 255.0, 0.0]), Some([0.0, 0.0, 255.0])),
        ];
        assert_eq!(
            strip_ansi(&raster_line(&cells, 6, Background::Rgb(BLACK))),
            "  ▀█  "
        );
        assert_eq!(strip_ansi(&raster_line(&cells, 1, Background::TermBg)), "▀");
    }

    /// `rasterLine` of 3.x, printed by Node as `[width, background, line]`, for one cell of each
    /// kind (no colour, background only, foreground only, both).
    const LINES_3X: &str = r#"[7,[9,9,9],"\u001b[48;2;9;9;9m \u001b[27m\u001b[38;2;9;9;9m\u001b[48;2;9;9;9m \u001b[27m\u001b[38;2;9;9;9m\u001b[48;2;1;2;3m▌\u001b[27m\u001b[38;2;255;0;0m\u001b[48;2;9;9;9m▀\u001b[27m\u001b[38;2;0;255;0m\u001b[48;2;0;0;255m█\u001b[0m\u001b[48;2;9;9;9m  \u001b[0m"]
[8,[9,9,9],"\u001b[48;2;9;9;9m  \u001b[27m\u001b[38;2;9;9;9m\u001b[48;2;9;9;9m \u001b[27m\u001b[38;2;9;9;9m\u001b[48;2;1;2;3m▌\u001b[27m\u001b[38;2;255;0;0m\u001b[48;2;9;9;9m▀\u001b[27m\u001b[38;2;0;255;0m\u001b[48;2;0;0;255m█\u001b[0m\u001b[48;2;9;9;9m  \u001b[0m"]
[2,[9,9,9],"\u001b[48;2;9;9;9m\u001b[27m\u001b[38;2;9;9;9m\u001b[48;2;9;9;9m \u001b[27m\u001b[38;2;9;9;9m\u001b[48;2;1;2;3m▌\u001b[0m\u001b[48;2;9;9;9m\u001b[0m"]
[0,[9,9,9],"\u001b[48;2;9;9;9m\u001b[0m\u001b[48;2;9;9;9m\u001b[0m"]
[-1,[9,9,9],"\u001b[48;2;9;9;9m\u001b[0m\u001b[48;2;9;9;9m\u001b[0m"]
[7,"term-bg","\u001b[49m \u001b[27m\u001b[39m\u001b[49m \u001b[7m\u001b[38;2;1;2;3m\u001b[49m▌\u001b[27m\u001b[38;2;255;0;0m\u001b[49m▀\u001b[27m\u001b[38;2;0;255;0m\u001b[48;2;0;0;255m█\u001b[0m\u001b[49m  \u001b[0m"]
[8,"term-bg","\u001b[49m  \u001b[27m\u001b[39m\u001b[49m \u001b[7m\u001b[38;2;1;2;3m\u001b[49m▌\u001b[27m\u001b[38;2;255;0;0m\u001b[49m▀\u001b[27m\u001b[38;2;0;255;0m\u001b[48;2;0;0;255m█\u001b[0m\u001b[49m  \u001b[0m"]
[2,"term-bg","\u001b[49m\u001b[27m\u001b[39m\u001b[49m \u001b[7m\u001b[38;2;1;2;3m\u001b[49m▌\u001b[0m\u001b[49m\u001b[0m"]
[0,"term-bg","\u001b[49m\u001b[0m\u001b[49m\u001b[0m"]
[-1,"term-bg","\u001b[49m\u001b[0m\u001b[49m\u001b[0m"]"#;

    #[test]
    fn rows_are_drawn_as_3x_draws_them() {
        let cells: Vec<Cell> = vec![
            (" ".into(), None, None),
            ("▌".into(), None, Some([1.0, 2.0, 3.0])),
            ("▀".into(), Some([255.0, 0.0, 0.0]), None),
            ("█".into(), Some([0.0, 255.0, 0.0]), Some([0.0, 0.0, 255.0])),
        ];
        for line in LINES_3X.lines() {
            let v = json_parse(line).unwrap();
            let width = v.idx(0).as_num().unwrap() as i64;
            let bg = match v.idx(1).as_arr() {
                Some(a) => Background::Rgb([
                    a[0].as_num().unwrap(),
                    a[1].as_num().unwrap(),
                    a[2].as_num().unwrap(),
                ]),
                None => Background::TermBg,
            };
            assert_eq!(
                raster_line(&cells, width, bg),
                v.idx(2).as_str().unwrap(),
                "{line}"
            );
        }
    }

    fn mugshot_host() -> MemHost {
        let mut h = MemHost::new();
        h.mkdir("/m");
        for e in std::fs::read_dir(sprites()).unwrap() {
            let e = e.unwrap();
            let name = e.file_name().into_string().unwrap();
            h.put(&format!("/m/{name}"), &std::fs::read(e.path()).unwrap());
        }
        h
    }

    #[test]
    fn frame_canvases() {
        let mut h = mugshot_host();
        h.mkdir("/m/sub.png");
        h.set_env("GAMEBAR_RUNTIME_DIR", "/m");
        let size = |w: f64, hh: f64| {
            Some(Canvas {
                width: w,
                height: hh,
            })
        };
        assert_eq!(image_size(&mut h, "/m/STFTL40.png"), size(30.0, 31.0));
        assert_eq!(image_size(&mut h, "/m"), None);
        assert_eq!(image_size(&mut h, "/m/nope.png"), None);
        assert_eq!(frame_canvas(&mut h, "/m"), size(30.0, 31.0));
        assert_eq!(frame_canvas(&mut h, "/nowhere"), None);
        let canvas = frame_canvas(&mut h, "/m");
        let names: Vec<String> = h
            .file_names()
            .into_iter()
            .filter(|n| n.ends_with(".png"))
            .collect();
        let widths: Vec<usize> = names
            .iter()
            .map(|f| rasterize(&mut h, f, 6, "octant", BLACK, canvas).unwrap()[0].len())
            .collect();
        assert!(widths.iter().all(|w| *w == widths[0]), "{widths:?}");
        let mut plain = |f: &str| rasterize(&mut h, f, 6, "octant", BLACK, None).unwrap()[0].len();
        assert!(plain("/m/STFST01.png") < plain("/m/STFTL40.png"));

        let img = Image {
            width: 2,
            height: 1,
            rgba: vec![1, 1, 1, 255, 2, 2, 2, 255],
        };
        let on = on_canvas(&img, size(4.0, 3.0)).unwrap();
        let alpha = |x: usize, y: usize| on.rgba[(y * on.width + x) * 4 + 3];
        assert!(on.width == 4 && on.height == 3);
        assert!(alpha(1, 2) == 255 && alpha(2, 2) == 255 && alpha(0, 2) == 0 && alpha(1, 0) == 0);
        assert!(matches!(
            on_canvas(&img, size(2.0, 1.0)),
            Some(Cow::Borrowed(_))
        ));
    }

    /// The 24 bytes of a PNG that `image_size` reads: a header declaring `width` x `height`.
    fn header(width: u32, height: u32) -> Vec<u8> {
        let mut b = PNG_SIGNATURE.to_vec();
        b.extend_from_slice(&13u32.to_be_bytes());
        b.extend_from_slice(b"IHDR");
        b.extend_from_slice(&width.to_be_bytes());
        b.extend_from_slice(&height.to_be_bytes());
        b
    }

    #[test]
    fn a_canvas_past_the_pixel_limit_leaves_the_frame_unread() {
        // A frames folder with a real sprite and a 24-byte header claiming the largest size a
        // PNG can declare: the canvas is that large, and drawing on it gives nothing (the element
        // draws its default) instead of a crash.
        let mut h = sandbox();
        h.mkdir("/f");
        h.put("/f/STFST01.png", &sprite("STFST01.png"));
        h.put("/f/huge.png", &header(u32::MAX, u32::MAX));
        let canvas = frame_canvas(&mut h, "/f");
        let most = u32::MAX as f64;
        assert_eq!(
            canvas,
            Some(Canvas {
                width: most,
                height: most
            })
        );
        assert!(rasterize(&mut h, "/f/STFST01.png", 6, "octant", BLACK, canvas).is_none());
        assert!(rasterize(&mut h, "/f/STFST01.png", 6, "octant", BLACK, None).is_some());
        // The limit itself: a canvas of MAX_SIDE on both sides is drawn on, one pixel more on
        // either side is not, however thin it is.
        assert_eq!(MAX_SIDE, 4096);
        let img = Image {
            width: 1,
            height: 1,
            rgba: vec![9, 9, 9, 255],
        };
        let canvas = |width: f64, height: f64| Some(Canvas { width, height });
        let at = on_canvas(&img, canvas(4096.0, 4096.0)).expect("a canvas at the limit");
        assert_eq!((at.width, at.height), (4096, 4096));
        assert!(on_canvas(&img, canvas(4097.0, 1.0)).is_none());
        assert!(on_canvas(&img, canvas(1.0, 4097.0)).is_none());
        assert!(on_canvas(&img, canvas(16_777_216.0, 1.0)).is_none());
    }

    /// Every face cache the corpus recorded, drawn again: each case's file after the render is
    /// rebuilt byte for byte from its file before, by converting the entries the render added in
    /// the order it added them.
    #[test]
    fn the_corpus_face_caches_are_drawn_again_byte_for_byte() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let package = "C:\\pkg";
        let runtime = "C:\\rt";
        let mut checked = 0;
        for case in std::fs::read_dir(root.join("corpus")).unwrap() {
            let case = case.unwrap().path();
            let after_dir = case.join("state/after/runtime");
            let Ok(names) = std::fs::read_dir(&after_dir) else {
                continue;
            };
            for n in names {
                let name = n.unwrap().file_name().into_string().unwrap();
                if !is_cache_file(&name) {
                    continue;
                }
                let expand = |b: Vec<u8>| {
                    String::from_utf8(b)
                        .unwrap()
                        .replace("{package}", &package.replace('\\', "\\\\"))
                };
                let after = expand(std::fs::read(after_dir.join(&name)).unwrap());
                let before = std::fs::read(case.join("state/before/runtime").join(&name))
                    .ok()
                    .map(expand);
                let mut h = MemHost::with_platform(Platform::Win32);
                h.set_env("GAMEBAR_RUNTIME_DIR", runtime);
                h.mkdir(runtime);
                let file = format!("{runtime}\\{name}");
                let before_keys: Vec<String> = match &before {
                    Some(b) => {
                        h.put(&file, b.as_bytes());
                        json_parse(b)
                            .unwrap()
                            .as_obj()
                            .unwrap()
                            .keys()
                            .into_iter()
                            .cloned()
                            .collect()
                    }
                    None => Vec::new(),
                };
                let hash = name
                    .trim_start_matches(FACES_PREFIX)
                    .trim_end_matches(".json");
                let all = json_parse(&after).unwrap();
                for key in all.as_obj().unwrap().keys() {
                    if before_keys.contains(key) {
                        continue;
                    }
                    let parts: Vec<&str> = key.split('|').collect();
                    let (img, stamp, spec) = (parts[0], parts[1], parts[2]);
                    let rel = img.strip_prefix(package).unwrap().replace('\\', "/");
                    h.put(
                        img,
                        &std::fs::read(root.join(rel.trim_start_matches('/'))).unwrap(),
                    );
                    let spec: Vec<&str> = spec.split('@').collect();
                    let bg: Vec<f64> = spec[2].split(',').map(|n| n.parse().unwrap()).collect();
                    let canvas = spec.get(3).map(|c| {
                        let (w, hh) = c.split_once('x').unwrap();
                        Canvas {
                            width: w.parse().unwrap(),
                            height: hh.parse().unwrap(),
                        }
                    });
                    h.replay("image.stamp", Value::str(stamp));
                    h.replay("faces.converter", Value::str(hash));
                    rasterize(
                        &mut h,
                        img,
                        spec[0].parse().unwrap(),
                        spec[1],
                        [bg[0], bg[1], bg[2]],
                        canvas,
                    )
                    .expect("drawn");
                    checked += 1;
                }
                let got = String::from_utf8(h.get(&file).unwrap().clone()).unwrap();
                assert!(
                    got == after,
                    "{} differs at byte {}",
                    case.display(),
                    crate::replay::first_difference(got.as_bytes(), after.as_bytes())
                );
            }
        }
        assert!(checked >= 25, "only {checked} entries checked");
    }

    /// Digests of 3.x's own conversions, computed with Node from src/kit/raster: every mugshot
    /// sprite (by name) at every step, at 3 rows on black, at 6 rows on [24, 32, 72] and a 30x31
    /// canvas, and at 9 rows on [24, 32, 72]. One `JSON.stringify(cells)` line per conversion,
    /// and the search errors as `String(error)` lines.
    #[test]
    fn conversions_match_3x_at_every_step() {
        use super::super::glyphs::STEPS;
        let mut names: Vec<String> = std::fs::read_dir(sprites())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n.ends_with(".png"))
            .collect();
        names.sort();
        let blue = [24.0, 32.0, 72.0];
        let canvas = Some(Canvas {
            width: 30.0,
            height: 31.0,
        });
        let (mut cells, mut errors) = (Sha1::new(), Vec::new());
        for n in &names {
            let img = decode_png(&sprite(n)).unwrap();
            for step in STEPS {
                for (rows, bg, cv) in [(3, BLACK, None), (6, blue, canvas), (9, blue, None)] {
                    let on = on_canvas(&img, cv).unwrap();
                    let out = convert_image(&on, rows, step, bg).unwrap();
                    cells.update(json_stringify(&cells_value(&out.rows), "").unwrap() + "\n");
                    errors.push(num_to_string(out.error));
                }
            }
        }
        assert_eq!(
            hex_lower(&cells.finalize()),
            "07346672caa9d273532954b99c8e06cdda231bb2"
        );
        assert_eq!(
            hex_lower(&Sha1::digest(errors.join("\n").as_bytes())),
            "7b39fc57623df134326ec4c6a897844a1e8ec81e"
        );
    }
}
