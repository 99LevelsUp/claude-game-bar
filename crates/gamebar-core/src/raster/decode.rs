//! Reads PNG files line by line: 8 bits a channel in grey, grey with alpha, RGB, RGBA and palette
//! colours, not interlaced.
//!
//! A file is only trusted for what it says once: its header is the first chunk, checked before
//! anything is unpacked, and a second one is an error. At any time there are two lines in memory,
//! whatever the file unpacks to. Checksums are not looked at.

use miniz_oxide::MZFlush;
use miniz_oxide::inflate::stream::{InflateState, inflate};
use miniz_oxide::{DataFormat, MZError};

use crate::cells::Rgba;

/// The bytes at the start of a file that tell its size.
pub const HEADER: usize = 33;
/// The most pixels on a side, and in all.
pub const MAX_SIDE: usize = 4096;
pub const MAX_PIXELS: usize = 2_000_000;

const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
const CUT: &str = "the image is cut short";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Grey,
    Rgb,
    Palette,
    GreyAlpha,
    Rgba,
}

impl Kind {
    fn channels(self) -> usize {
        match self {
            Kind::Grey | Kind::Palette => 1,
            Kind::GreyAlpha => 2,
            Kind::Rgb => 3,
            Kind::Rgba => 4,
        }
    }
}

/// What a file says about its image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub width: usize,
    pub height: usize,
    kind: Kind,
}

/// The number in the four bytes at `at`.
fn number(bytes: &[u8], at: usize) -> Option<usize> {
    let bytes = bytes.get(at..)?.first_chunk()?;
    usize::try_from(u32::from_be_bytes(*bytes)).ok()
}

/// The header in the first bytes of a file.
pub fn header(file: &[u8]) -> Result<Header, String> {
    if !file.starts_with(SIGNATURE) {
        return Err("not a PNG file".into());
    }
    let is_first = number(file, 8) == Some(13) && file.get(12..16) == Some(b"IHDR");
    let (Some(width), Some(height), Some(rest)) =
        (number(file, 16), number(file, 20), file.get(24..29))
    else {
        return Err(CUT.into());
    };
    if !is_first {
        return Err("the PNG file has no header".into());
    }
    let kind = match rest {
        [8, 0, 0, 0, 0] => Kind::Grey,
        [8, 2, 0, 0, 0] => Kind::Rgb,
        [8, 3, 0, 0, 0] => Kind::Palette,
        [8, 4, 0, 0, 0] => Kind::GreyAlpha,
        [8, 6, 0, 0, 0] => Kind::Rgba,
        _ => return Err("only PNG files with 8 bits a channel, not interlaced, are drawn".into()),
    };
    if width == 0 || height == 0 {
        return Err("the image has no pixels".into());
    }
    if width.max(height) > MAX_SIDE || width * height > MAX_PIXELS {
        return Err(format!(
            "the image has more than {MAX_SIDE} pixels on a side or {MAX_PIXELS} in all"
        ));
    }
    Ok(Header {
        width,
        height,
        kind,
    })
}

/// What turns the bytes of a line into colours.
struct Colors<'f> {
    kind: Kind,
    palette: &'f [u8],
    /// The opacity of the palette's colours, or the one colour that is clear.
    clear: &'f [u8],
}

impl Colors<'_> {
    fn of(&self, pixel: &[u8]) -> Rgba {
        // One colour of 16 bits a channel stands for the clear one.
        let is_clear = |color: &[u8]| {
            self.clear.len() == color.len() * 2
                && color
                    .iter()
                    .enumerate()
                    .all(|(i, c)| self.clear[i * 2] == 0 && self.clear[i * 2 + 1] == *c)
        };
        let alpha = |color| if is_clear(color) { 0 } else { 255 };
        match (self.kind, pixel) {
            (Kind::Grey, &[v]) => Rgba([v, v, v, alpha(pixel)]),
            (Kind::Rgb, &[r, g, b]) => Rgba([r, g, b, alpha(pixel)]),
            (Kind::GreyAlpha, &[v, a]) => Rgba([v, v, v, a]),
            (Kind::Rgba, &[r, g, b, a]) => Rgba([r, g, b, a]),
            (Kind::Palette, &[i]) => {
                let i = usize::from(i);
                // A colour that the palette does not have is black.
                let color = self.palette.get(i * 3..i * 3 + 3).unwrap_or(&[0; 3]);
                let alpha = self.clear.get(i).copied().unwrap_or(255);
                Rgba([color[0], color[1], color[2], alpha])
            }
            _ => Rgba::TRANSPARENT,
        }
    }
}

/// Undoes the filter that the first byte of `line` names, with the line `above`.
fn unfilter(line: &mut [u8], above: &[u8], channels: usize) -> Result<(), String> {
    let (filter, line) = line.split_first_mut().ok_or(CUT)?;
    let above = &above[1..];
    for i in 0..line.len() {
        let left = i.checked_sub(channels);
        let a = left.map_or(0, |at| line[at]);
        let b = above[i];
        let c = left.map_or(0, |at| above[at]);
        let guess = match filter {
            0 => break,
            1 => a,
            2 => b,
            3 => u8::midpoint(a, b),
            4 => {
                let (near, x, y) = (i32::from(a) + i32::from(b) - i32::from(c), a, b);
                let far = |v: u8| (near - i32::from(v)).abs();
                if far(x) <= far(y) && far(x) <= far(c) {
                    x
                } else if far(y) <= far(c) {
                    y
                } else {
                    c
                }
            }
            _ => return Err("the PNG file has an unknown filter".into()),
        };
        line[i] = line[i].wrapping_add(guess);
    }
    Ok(())
}

/// Hands the lines of the image in `file` to `take`, the uppermost first, until it answers that it
/// needs no more.
pub fn lines(file: &[u8], mut take: impl FnMut(usize, &[Rgba]) -> bool) -> Result<(), String> {
    let header = header(file)?;
    let channels = header.kind.channels();
    let mut colors = Colors {
        kind: header.kind,
        palette: &[],
        clear: &[],
    };
    let mut state = InflateState::new_boxed(DataFormat::Zlib);
    let mut line = vec![0; 1 + header.width * channels];
    let mut above = line.clone();
    let mut pixels = vec![Rgba::TRANSPARENT; header.width];
    let (mut filled, mut y) = (0, 0);
    let mut at = HEADER;
    while let Some(length) = number(file, at) {
        let start = at + 8;
        let end = start.checked_add(length).ok_or(CUT)?;
        let (Some(name), Some(data)) = (file.get(at + 4..start), file.get(start..end)) else {
            return Err(CUT.into());
        };
        at = end.checked_add(4).ok_or(CUT)?;
        match name {
            b"IHDR" => return Err("the PNG file has two headers".into()),
            b"PLTE" => colors.palette = data,
            b"tRNS" => colors.clear = data,
            b"IEND" => break,
            _ => {}
        }
        if name != b"IDAT" {
            continue;
        }
        if header.kind == Kind::Palette && colors.palette.is_empty() {
            return Err("the PNG file has no palette".into());
        }
        let mut rest = data;
        loop {
            let done = inflate(&mut state, rest, &mut line[filled..], MZFlush::None);
            // It asks for more of either with this error.
            if done.status.is_err_and(|e| e != MZError::Buf) {
                return Err("the PNG file is damaged".into());
            }
            rest = &rest[done.bytes_consumed..];
            filled += done.bytes_written;
            if filled == line.len() {
                unfilter(&mut line, &above, channels)?;
                for (to, pixel) in pixels.iter_mut().zip(line[1..].chunks_exact(channels)) {
                    *to = colors.of(pixel);
                }
                if !take(y, &pixels) || y + 1 == header.height {
                    return Ok(());
                }
                y += 1;
                filled = 0;
                std::mem::swap(&mut line, &mut above);
            } else if done.bytes_consumed == 0 && done.bytes_written == 0 {
                break;
            }
        }
    }
    Err(CUT.into())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn chunk(name: &[u8], data: &[u8]) -> Vec<u8> {
        let length = (data.len() as u32).to_be_bytes();
        [&length, name, data, &[0; 4]].concat()
    }

    /// A PNG file with `raw` as its lines, each after its filter.
    pub fn png(size: [u32; 2], kind: u8, raw: &[u8], extra: &[(&[u8], &[u8])]) -> Vec<u8> {
        let size = size.map(u32::to_be_bytes).concat();
        let packed = miniz_oxide::deflate::compress_to_vec_zlib(raw, 6);
        let mut file = SIGNATURE.to_vec();
        file.extend(chunk(b"IHDR", &[&size[..], &[8, kind, 0, 0, 0]].concat()));
        for (name, data) in extra {
            file.extend(chunk(name, data));
        }
        // In two parts, as large files have it.
        let (one, two) = packed.split_at(packed.len() / 2);
        file.extend(chunk(b"IDAT", one));
        file.extend(chunk(b"IDAT", two));
        file.extend(chunk(b"IEND", &[]));
        file
    }

    /// An RGBA file with a pixel of `of` for each column and row.
    pub fn picture(width: usize, height: usize, of: impl Fn(usize, usize) -> [u8; 4]) -> Vec<u8> {
        let line = |y| {
            let pixels = (0..width).flat_map(|x| of(x, y)).collect::<Vec<u8>>();
            [vec![0], pixels].concat()
        };
        let raw = (0..height).flat_map(line).collect::<Vec<u8>>();
        png([width as u32, height as u32], 6, &raw, &[])
    }

    fn pixels(file: &[u8]) -> Result<Vec<[u8; 4]>, String> {
        let mut all = Vec::new();
        lines(file, |y, line| {
            assert_eq!(all.len(), y * line.len());
            all.extend(line.iter().map(|c| c.0));
            true
        })?;
        Ok(all)
    }

    #[test]
    fn every_kind_of_colour_is_read() {
        let of =
            |kind, raw: &[u8], extra: &[(&[u8], &[u8])]| pixels(&png([2, 1], kind, raw, extra));
        let grey = [[7, 7, 7, 255], [9, 9, 9, 255]];
        assert_eq!(of(0, &[0, 7, 9], &[]).unwrap(), grey);
        let clear = of(0, &[0, 7, 9], &[(b"tRNS", &[0, 9])]).unwrap();
        assert_eq!(clear, [[7, 7, 7, 255], [9, 9, 9, 0]]);
        let rgb = [0, 1, 2, 3, 4, 5, 6];
        assert_eq!(of(2, &rgb, &[]).unwrap(), [[1, 2, 3, 255], [4, 5, 6, 255]]);
        let clear = of(2, &rgb, &[(b"tRNS", &[0, 1, 0, 2, 0, 3])]).unwrap();
        assert_eq!(clear, [[1, 2, 3, 0], [4, 5, 6, 255]]);
        let grey = of(4, &[0, 7, 100, 9, 0], &[]).unwrap();
        assert_eq!(grey, [[7, 7, 7, 100], [9, 9, 9, 0]]);
        let rgba = of(6, &[0, 1, 2, 3, 4, 5, 6, 7, 8], &[]).unwrap();
        assert_eq!(rgba, [[1, 2, 3, 4], [5, 6, 7, 8]]);
        let palette: (&[u8], &[u8]) = (b"PLTE", &[1, 2, 3, 4, 5, 6]);
        let is = of(3, &[0, 1, 0], &[palette, (b"tRNS", &[50])]).unwrap();
        assert_eq!(is, [[4, 5, 6, 255], [1, 2, 3, 50]]);
        let is = of(3, &[0, 1, 2], &[palette]).unwrap();
        assert_eq!(is, [[4, 5, 6, 255], [0, 0, 0, 255]]);
        assert!(of(3, &[0, 1, 0], &[]).unwrap_err().contains("palette"));
    }

    #[test]
    fn every_filter_is_undone() {
        // Two channels, so that the pixel to the left is two bytes away.
        let raw = [
            [0, 10, 20, 30, 40],
            [1, 1, 2, 3, 4],
            [2, 1, 1, 1, 1],
            [3, 10, 10, 10, 10],
            [4, 1, 1, 1, 1],
        ];
        let is = pixels(&png([2, 5], 4, raw.as_flattened(), &[])).unwrap();
        let is: Vec<_> = is
            .chunks(2)
            .map(|p| [p[0][0], p[0][3], p[1][0], p[1][3]])
            .collect();
        let above = [1, 2, 4, 6].map(|v| v + 1);
        // The mean of the left and the upper one, rounded down.
        let mean = [10 + above[0] / 2, 10 + above[1] / 2];
        let means = [
            mean[0],
            mean[1],
            10 + u8::midpoint(mean[0], above[2]),
            10 + u8::midpoint(mean[1], above[3]),
        ];
        assert_eq!(is[..4], [[10, 20, 30, 40], [1, 2, 4, 6], above, means]);
        assert_eq!(is[4], means.map(|v| v + 1));
        // The last filter adds to the upper, to the left or to the one between, whichever is
        // nearest to left + upper - between.
        let last = |upper: [u8; 2], line: [u8; 2]| {
            let raw = [[0, upper[0], upper[1]], [4, line[0], line[1]]];
            let is = pixels(&png([2, 2], 0, raw.as_flattened(), &[])).unwrap();
            [is[2][0], is[3][0]]
        };
        assert_eq!(last([10, 20], [40, 1]), [50, 51]);
        assert_eq!(last([20, 30], [246, 1]), [10, 21]);
        assert_eq!(last([10, 60], [2, 1]), [12, 61]);
        // As near to the upper one as to the one between, it is the upper one.
        assert_eq!(last([10, 8], [1, 1]), [11, 9]);
        assert!(pixels(&png([1, 1], 0, &[5, 0], &[])).is_err());
    }

    #[test]
    fn a_file_with_two_sizes_or_without_an_end_is_refused() {
        let good = png([2, 2], 0, &[0, 1, 2, 0, 3, 4], &[]);
        assert_eq!(pixels(&good).unwrap().len(), 4);
        let second = &good[8..HEADER];
        let two = [&good[..HEADER], second, &good[HEADER..]].concat();
        assert!(pixels(&two).unwrap_err().contains("two headers"));
        let late = [&good[..8], &chunk(b"gAMA", &[0; 13]), &good[8..]].concat();
        assert!(header(&late).unwrap_err().contains("no header"));
        for length in 0..good.len() - 30 {
            assert!(pixels(&good[..length]).is_err(), "{length}");
        }
        assert!(header(&good[..HEADER]).is_ok());
        let short = png([2, 2], 0, &[0, 1, 2, 0], &[]);
        assert_eq!(pixels(&short).unwrap_err(), CUT);
        let mut damaged = good.clone();
        damaged[HEADER + 8] = 0;
        assert!(pixels(&damaged).unwrap_err().contains("damaged"));
        assert!(header(b"GIF89a").is_err());
    }

    #[test]
    fn sizes_past_the_limits_are_refused_by_the_header_alone() {
        let of = |w: u32, h: u32| header(&png([w, h], 0, &[], &[]));
        for (w, h) in [(4096, 1), (1, 4096), (2000, 1000)] {
            assert!(of(w, h).is_ok(), "{w} x {h}");
        }
        for (w, h) in [(4097, 1), (1, 4097), (2001, 1000), (u32::MAX, u32::MAX)] {
            assert!(of(w, h).unwrap_err().contains("more than"), "{w} x {h}");
        }
        assert!(of(0, 1).is_err() && of(1, 0).is_err());
        let mut deep = png([1, 1], 0, &[0, 0], &[]);
        deep[24] = 16;
        assert!(header(&deep).unwrap_err().contains("8 bits"));
        deep[24..29].copy_from_slice(&[8, 0, 0, 0, 1]);
        assert!(header(&deep).unwrap_err().contains("interlaced"));
    }

    #[test]
    fn what_a_file_has_too_much_of_is_not_unpacked() {
        // Blocks as they are, the last of which is none: whoever gets there fails.
        let block = |bytes: &[u8]| {
            let size = bytes.len() as u16;
            [&[0][..], &size.to_le_bytes(), &(!size).to_le_bytes(), bytes].concat()
        };
        let good = block(&[0, 1, 2, 0, 3, 4]);
        let more = [block(&[0; 60_000]), vec![7; 9]].concat();
        let file = |blocks: &[u8]| {
            let mut file = png([2, 2], 0, &[], &[]);
            file.truncate(HEADER);
            file.extend(chunk(b"IDAT", &[&[0x78, 1], blocks].concat()));
            file
        };
        let is = pixels(&file(&[good, more.clone()].concat())).unwrap();
        assert_eq!(
            is.concat().iter().step_by(4).collect::<Vec<_>>(),
            [&1, &2, &3, &4]
        );
        assert!(pixels(&file(&[block(&[0]), vec![7; 9]].concat())).is_err());
        let mut seen = 0;
        let file = picture(3, 100, |_, _| [0; 4]);
        lines(&file, |y, _| {
            seen += 1;
            y < 4
        })
        .unwrap();
        assert_eq!(seen, 5);
    }
}
