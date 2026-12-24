//! Images scaled to cells: 8 x 8 colours with their opacity for each.
//!
//! What stands here depends on the file and the size alone. Which glyph comes closest depends on
//! what else is drawn in the cell, and is decided when that is known ([`super::pick`]).

use std::collections::BTreeMap;
use std::ops::Index;

use super::decode::{header, lines};
use super::pick::{PARTS, Picture};
use crate::cells::Rgba;

/// The parts of a cell on each side.
const SIDE: usize = 8;
/// The most bytes of a file with an image.
pub const MAX_FILE: usize = 4 << 20;
/// The most cells of one tile.
pub const MAX_CELLS: usize = 4096;

/// A width and a height, in pixels or in cells.
pub type Size = (usize, usize);

/// Which part of a file is drawn, and how large.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Job {
    /// The file in the skin's package.
    pub path: String,
    /// The columns and rows of equal frames the file has, and which of them it is, from 0.
    pub sheet: Option<(Size, usize)>,
    /// The pixels of the common canvas. The image stands on its bottom edge in the middle.
    pub canvas: Size,
    /// The cells that the canvas fills.
    pub cells: Size,
}

/// An image scaled to its cells.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tile {
    columns: usize,
    cells: Vec<Picture>,
}

impl Tile {
    /// Its width and height in cells.
    pub fn size(&self) -> Size {
        (self.columns, self.cells.len() / self.columns)
    }

    #[cfg(test)]
    pub(crate) fn of(columns: usize, cells: Vec<Picture>) -> Tile {
        Tile { columns, cells }
    }

    /// The bytes of a tile of so many cells.
    pub fn bytes_of((columns, rows): Size) -> usize {
        columns * rows * size_of::<Picture>()
    }

    pub fn bytes(&self) -> usize {
        size_of_val(&self.cells[..])
    }
}

/// The picture of the cell in a column and a row.
impl Index<[usize; 2]> for Tile {
    type Output = Picture;

    fn index(&self, [x, y]: [usize; 2]) -> &Picture {
        assert!(x < self.columns, "no column {x}");
        &self.cells[y * self.columns + x]
    }
}

/// The size of one of the equal frames of an image.
pub fn frame_size(image: Size, sheet: Size) -> Size {
    (image.0 / sheet.0.max(1), image.1 / sheet.1.max(1))
}

/// The cells in which a canvas of `width` by `height` pixels is drawn when there is `room` for it: as
/// large as fits in its proportions, a cell being twice as high as wide, and in no more columns
/// than it has pixels. What is left of a whole cell is rounded up, so an edge is never faint.
pub fn fit((width, height): Size, room: Size) -> Size {
    let columns_of = |rows: usize| (2 * rows * width).div_ceil(height).clamp(1, width);
    let rows_of = |columns: usize| (columns * height).div_ceil(2 * width).max(1);
    let of_rows = |rows: usize| {
        let columns = columns_of(rows);
        match columns > room.0 {
            true => (room.0.max(1), rows_of(room.0.max(1)).min(rows)),
            false => (columns, rows),
        }
    };
    let mut rows = room.1.min(height.div_ceil(2)).max(1);
    let mut size = of_rows(rows);
    while size.0 * size.1 > MAX_CELLS {
        rows = size.1.min(rows) - 1;
        size = of_rows(rows.max(1));
    }
    size
}

/// For each pixel of a stretch of a canvas, the parts it lends its colour to and how much of it.
/// `canvas` pixels are scaled to `parts`; the stretch has `count` pixels from `start` on.
fn shares(canvas: usize, parts: usize, start: usize, count: usize) -> Vec<Vec<(usize, f32)>> {
    let mut all = vec![Vec::new(); count];
    let mut lend = |pixel: usize, part: usize, share: f64| {
        if let Some(shares) = pixel.checked_sub(start).and_then(|i| all.get_mut(i))
            && share > 0.0
        {
            shares.push((part, share as f32));
        }
    };
    let step = canvas as f64 / parts as f64;
    for part in 0..parts {
        if step > 1.0 {
            // A part shows the mean of the pixels it covers.
            let (from, to) = (part as f64 * step, (part + 1) as f64 * step);
            for pixel in from as usize..(to.ceil() as usize).min(canvas) {
                let covered = to.min((pixel + 1) as f64) - from.max(pixel as f64);
                lend(pixel, part, covered / step);
            }
        } else {
            // It lies between two pixels.
            let at = ((part as f64 + 0.5) * step - 0.5).clamp(0.0, (canvas - 1) as f64);
            let before = at as usize;
            let share = at - before as f64;
            lend(before, part, 1.0 - share);
            lend(before + 1, part, share);
        }
    }
    all
}

/// Colours weighted by their opacity, added up.
type Sums = Vec<[f32; 4]>;

fn finished(sum: [f32; 4]) -> Rgba {
    let [r, g, b, alpha] = sum;
    let rounded = |v: f32| (v + 0.5) as u8;
    match rounded(alpha) {
        0 => Rgba::TRANSPARENT,
        a => Rgba([
            rounded(r / alpha),
            rounded(g / alpha),
            rounded(b / alpha),
            a,
        ]),
    }
}

/// Draws the image in `file` as `job` says.
pub fn convert(file: &[u8], job: &Job) -> Result<Tile, String> {
    let image = header(file)?;
    let (sheet, frame) = job.sheet.unwrap_or(((1, 1), 0));
    let (width, height) = frame_size((image.width, image.height), sheet);
    if width == 0 || height == 0 {
        return Err("the image has fewer pixels than frames".into());
    }
    let (left, top) = (frame % sheet.0 * width, frame / sheet.0 * height);
    if top + height > image.height {
        return Err(format!("the image has no frame {}", frame + 1));
    }
    let (columns, rows) = job.cells;
    if columns == 0 || rows == 0 || columns.saturating_mul(rows) > MAX_CELLS {
        return Err("the image is drawn too large".into());
    }
    // The file may have changed since the canvas was made for it.
    let canvas = (job.canvas.0.max(width), job.canvas.1.max(height));
    let middle = (canvas.0 - width) / 2;
    let across = shares(canvas.0, columns * SIDE, middle, width);
    let down = shares(canvas.1, rows * SIDE, canvas.1 - height, height);

    let mut cells = vec![[Rgba::TRANSPARENT; PARTS]; columns * rows];
    // The rows of parts that lines still lend colours to.
    let mut open: BTreeMap<usize, Sums> = BTreeMap::new();
    let mut close = |row: usize, sums: Sums| {
        for (column, sum) in sums.into_iter().enumerate() {
            let cell = row / SIDE * columns + column / SIDE;
            cells[cell][row % SIDE * SIDE + column % SIDE] = finished(sum);
        }
    };
    let mut line = vec![[0.0; 4]; columns * SIDE];
    lines(file, |y, pixels| {
        let Some(y) = y.checked_sub(top) else {
            return true;
        };
        line.fill([0.0; 4]);
        for (Rgba([r, g, b, alpha]), shares) in pixels[left..].iter().zip(&across) {
            let alpha = f32::from(*alpha);
            let color = [r, g, b].map(|c| f32::from(*c) * alpha);
            for (part, share) in shares {
                let sum = &mut line[*part];
                for i in 0..3 {
                    sum[i] += color[i] * share;
                }
                sum[3] += alpha * share;
            }
        }
        for (row, share) in &down[y] {
            let sums = open
                .entry(*row)
                .or_insert_with(|| vec![[0.0; 4]; line.len()]);
            for (sum, part) in sums.iter_mut().zip(&line) {
                for i in 0..4 {
                    sum[i] += part[i] * share;
                }
            }
        }
        // No later line lends to a row before the first one of the next line.
        let next = down.get(y + 1).and_then(|rows| rows.first());
        while let Some(row) = open.first_entry()
            && next.is_none_or(|(next, _)| row.key() < next)
        {
            let (row, sums) = row.remove_entry();
            close(row, sums);
        }
        y + 1 < height
    })?;
    Ok(Tile { columns, cells })
}

#[cfg(test)]
mod tests {
    use super::super::decode::tests::picture;
    use super::*;

    const RED: [u8; 4] = [200, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 200, 255];
    const CLEAR: [u8; 4] = [0, 255, 0, 0];

    fn job(canvas: Size, cells: Size) -> Job {
        Job {
            path: "a.png".into(),
            sheet: None,
            canvas,
            cells,
        }
    }

    /// The colour of a part of a tile, counted over all cells.
    fn part(tile: &Tile, x: usize, y: usize) -> [u8; 4] {
        tile[[x / 8, y / 8]][y % 8 * 8 + x % 8].0
    }

    #[test]
    fn an_image_is_fitted_and_never_enlarged() {
        for (image, room, size) in [
            // As high as there is room, and as wide as that asks for, rounded up.
            ((24, 29), (200, 5), (9, 5)),
            ((24, 29), (200, 16), (24, 15)),
            ((24, 29), (4, 5), (4, 3)),
            // A pixel is at least a cell wide and half a cell high.
            ((3, 3), (200, 50), (3, 2)),
            ((1, 1), (9, 9), (1, 1)),
            ((8, 16), (8, 8), (8, 8)),
            ((100, 1), (50, 5), (50, 1)),
            ((1, 100), (50, 5), (1, 5)),
            // No room is one cell, and no tile is too large.
            ((24, 29), (0, 0), (1, 1)),
            ((4000, 1000), (4000, 500), (176, 22)),
        ] {
            assert_eq!(fit(image, room), size, "{image:?} in {room:?}");
        }
        for image in [(1, 4096), (4096, 1), (4096, 976), (2000, 2000), (17, 4000)] {
            for room in [(9000, 9000), (4096, 3), (3, 4096)] {
                let (columns, rows) = fit(image, room);
                assert!(columns * rows <= MAX_CELLS && columns * rows > 0);
                assert!(columns <= image.0.min(room.0) && rows <= room.1);
            }
        }
    }

    #[test]
    fn colours_stay_where_they_are() {
        let file = picture(8, 16, |x, y| if x < 4 && y < 8 { RED } else { BLUE });
        let tile = convert(&file, &job((8, 16), (1, 1))).unwrap();
        for (x, y, color) in [
            (0, 0, RED),
            (3, 3, RED),
            (4, 3, BLUE),
            (3, 4, BLUE),
            (7, 7, BLUE),
        ] {
            assert_eq!(part(&tile, x, y), color, "{x}, {y}");
        }
        // Scaled down it is the mean of all that a part covers.
        let file = picture(32, 64, |x, y| if (x + y) % 2 == 0 { RED } else { BLUE });
        let tile = convert(&file, &job((32, 64), (1, 1))).unwrap();
        assert!(tile.cells[0].iter().all(|c| c.0 == [100, 0, 100, 255]));
        let file = picture(24, 48, |x, _| if x % 3 == 1 { RED } else { BLUE });
        let tile = convert(&file, &job((24, 48), (1, 1))).unwrap();
        assert!(tile.cells[0].iter().all(|c| c.0 == [67, 0, 133, 255]));
        // Scaled up it goes from the middle of one pixel to that of the next.
        let file = picture(2, 4, |x, _| if x == 0 { RED } else { BLUE });
        let tile = convert(&file, &job((2, 4), (1, 1))).unwrap();
        let blue: Vec<u8> = (0..8).map(|x| part(&tile, x, 3)[2]).collect();
        assert_eq!(blue, [0, 0, 25, 75, 125, 175, 200, 200]);
        // 3 pixels over 2 parts: the middle one is shared.
        let shares = shares(3, 2, 0, 3);
        let thirds = |all: &[(usize, f32)]| -> Vec<(usize, i32)> {
            let third = |(part, share): &(usize, f32)| (*part, (share * 3.0).round() as i32);
            all.iter().map(third).collect()
        };
        assert_eq!(thirds(&shares[0]), [(0, 2)]);
        assert_eq!(thirds(&shares[1]), [(0, 1), (1, 1)]);
        assert_eq!(thirds(&shares[2]), [(1, 2)]);
    }

    #[test]
    fn the_colour_of_clear_pixels_does_not_show() {
        for size in [16, 6] {
            let file = picture(
                size,
                size * 2,
                |x, _| if x < size / 2 { RED } else { CLEAR },
            );
            let tile = convert(&file, &job((size, size * 2), (1, 1))).unwrap();
            for y in 0..8 {
                for x in 0..8 {
                    let [r, g, b, alpha] = part(&tile, x, y);
                    assert!(alpha == 0 || [r, g, b] == [200, 0, 0], "{size}: {x}, {y}");
                }
                assert_eq!((part(&tile, 0, y), part(&tile, 7, y)[3]), (RED, 0));
            }
        }
    }

    #[test]
    fn a_smaller_frame_stands_in_the_middle_of_the_bottom() {
        let file = picture(4, 8, |_, _| RED);
        let tile = convert(&file, &job((16, 32), (2, 2))).unwrap();
        assert_eq!(tile.size(), (2, 2));
        for (x, y, color) in [(8, 15, RED), (6, 15, RED), (6, 12, RED), (9, 12, RED)] {
            assert_eq!(part(&tile, x, y), color, "{x}, {y}");
        }
        for (x, y) in [(5, 15), (10, 15), (8, 11), (0, 0)] {
            assert_eq!(part(&tile, x, y)[3], 0, "{x}, {y}");
        }
        // A file that has grown since is drawn whole.
        let tile = convert(&file, &job((2, 2), (1, 1))).unwrap();
        assert!(tile.cells[0].iter().all(|c| c.0 == RED));
    }

    #[test]
    fn a_frame_of_a_sheet_has_nothing_of_its_neighbours() {
        // Each frame of 8 x 16 has a colour of its own; the last column belongs to none.
        let color = |x: usize, y: usize| [(x / 8 * 50) as u8, (y / 16 * 100) as u8, 0, 255];
        let file = picture(25, 32, color);
        for frame in 0..6 {
            let mut job = job((8, 16), (1, 1));
            job.sheet = Some(((3, 2), frame));
            let tile = convert(&file, &job).unwrap();
            let want = color(frame % 3 * 8, frame / 3 * 16);
            assert!(tile.cells[0].iter().all(|c| c.0 == want), "{frame}");
        }
        let mut job = job((8, 16), (1, 1));
        job.sheet = Some(((3, 2), 6));
        assert!(convert(&file, &job).unwrap_err().contains("no frame 7"));
        job.sheet = Some(((26, 1), 0));
        assert!(convert(&file, &job).is_err());
    }

    #[test]
    fn no_part_is_left_out_at_any_size() {
        for (width, height) in [(1, 1), (7, 3), (24, 29), (65, 40), (200, 9)] {
            let file = picture(width, height, |_, _| RED);
            for room in [(1, 1), (5, 3), (13, 5), (40, 16)] {
                let cells = fit((width, height), room);
                let tile = convert(&file, &job((width, height), cells)).unwrap();
                let all = tile.cells.iter().flatten();
                assert_eq!(all.filter(|c| c.0 != RED).count(), 0, "{width}, {room:?}");
            }
        }
    }

    #[test]
    fn a_tile_past_the_limit_is_refused() {
        let file = picture(4, 4, |_, _| RED);
        for cells in [(MAX_CELLS + 1, 1), (0, 1), (1, 0), (usize::MAX, 2)] {
            assert!(convert(&file, &job((4, 4), cells)).is_err());
        }
        let tile = convert(&file, &job((4, 4), (64, 64))).unwrap();
        assert_eq!(tile.bytes(), 1 << 20);
    }
}
