//! A PNG decoder for the images skins draw.
//!
//! Minimal, enough for the face sprites: 8-bit greyscale, grey+alpha, RGB, RGBA and palette
//! images, no interlace. It is as lenient as 3.x's: chunk CRCs are not checked, a chunk cut short
//! by the end of the file is read as far as it goes, pixel data that ends early reads as zero, a
//! palette index past the palette's end gives zero, and an unknown filter type leaves its line
//! unfiltered. Everything 3.x threw on is an error here.

/// A decoded image: 4 bytes (r, g, b, a) per pixel, row by row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

fn u32_be(buf: &[u8], at: usize) -> Result<u32, String> {
    match buf.get(at..at.checked_add(4).ok_or("out of range")?) {
        Some(b) => Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]])),
        None => Err(format!("The value of \"offset\" is out of range ({at})")),
    }
}

/// `buf.subarray(from, to)`: clamped to the buffer.
fn sub(buf: &[u8], from: usize, to: usize) -> &[u8] {
    let to = to.min(buf.len());
    &buf[from.min(to)..to]
}

/// A zeroed buffer of `n` bytes, or the error an allocation that fails gives.
fn alloc(n: Option<usize>) -> Result<Vec<u8>, String> {
    let n = n.ok_or("Array buffer allocation failed")?;
    let mut v = Vec::new();
    v.try_reserve_exact(n)
        .map_err(|_| "Array buffer allocation failed".to_string())?;
    v.resize(n, 0);
    Ok(v)
}

/// Decodes a PNG file's bytes.
pub fn decode_png(buf: &[u8]) -> Result<Image, String> {
    if u32_be(buf, 0)? != 0x8950_4e47 {
        return Err("not a PNG".into());
    }
    let mut o = 8usize;
    let (mut width, mut height) = (0usize, 0usize);
    let (mut depth, mut kind, mut interlace) = (None::<u8>, None::<u8>, None::<u8>);
    let mut palette: Option<&[u8]> = None;
    let mut trns: Option<&[u8]> = None;
    let mut idat: Vec<u8> = Vec::new();
    while o < buf.len() {
        let len = u32_be(buf, o)? as usize;
        let tag = sub(buf, o + 4, o + 8);
        let d = sub(buf, o + 8, o.saturating_add(8).saturating_add(len));
        match tag {
            b"IHDR" => {
                width = u32_be(d, 0)? as usize;
                height = u32_be(d, 4)? as usize;
                depth = d.get(8).copied();
                kind = d.get(9).copied();
                interlace = d.get(12).copied();
            }
            b"PLTE" => palette = Some(d),
            b"tRNS" => trns = Some(d),
            b"IDAT" => idat.extend_from_slice(d),
            b"IEND" => break,
            _ => {}
        }
        o = o.saturating_add(12).saturating_add(len);
    }
    if depth != Some(8) || interlace.is_some_and(|i| i != 0) {
        let show = |v: Option<u8>| v.map_or("undefined".to_string(), |n| n.to_string());
        return Err(format!(
            "unsupported PNG (depth {}, interlace {})",
            show(depth),
            show(interlace)
        ));
    }
    let ch: usize = match kind {
        Some(0) => 1,
        Some(2) => 3,
        Some(3) => 1,
        Some(4) => 2,
        Some(6) => 4,
        _ => return Err("The argument 'size' is invalid. Received NaN".into()),
    };
    // Node's inflateSync: a zlib stream, its header and checksum checked; bytes after its end
    // are ignored.
    let raw = miniz_oxide::inflate::decompress_to_vec_zlib(&idat)
        .map_err(|e| format!("inflate failed: {:?}", e.status))?;
    let stride = width.checked_mul(ch);
    let mut px = alloc(stride.and_then(|s| s.checked_mul(height)))?;
    let stride = stride.unwrap_or_default();
    for y in 0..height {
        let start = y * (stride + 1);
        let f = raw.get(start).copied();
        for x in 0..stride {
            let a = if x >= ch {
                px[y * stride + x - ch] as i32
            } else {
                0
            };
            let b = if y > 0 {
                px[(y - 1) * stride + x] as i32
            } else {
                0
            };
            let c = if x >= ch && y > 0 {
                px[(y - 1) * stride + x - ch] as i32
            } else {
                0
            };
            // A byte past the end of the data is undefined in 3.x, which every filter turns
            // into NaN and the store into 0.
            let v = match raw.get(start + 1 + x) {
                None => 0,
                Some(&v) => {
                    let v = v as i32;
                    match f {
                        Some(1) => v + a,
                        Some(2) => v + b,
                        Some(3) => v + ((a + b) >> 1),
                        Some(4) => {
                            let p = a + b - c;
                            let (pa, pb, pc) = ((p - a).abs(), (p - b).abs(), (p - c).abs());
                            v + if pa <= pb && pa <= pc {
                                a
                            } else if pb <= pc {
                                b
                            } else {
                                c
                            }
                        }
                        _ => v,
                    }
                }
            };
            px[y * stride + x] = (v & 255) as u8;
        }
    }
    let n = width.checked_mul(height);
    let mut rgba = alloc(n.and_then(|n| n.checked_mul(4)))?;
    let n = n.unwrap_or_default();
    // A palette entry past the palette's end is undefined in 3.x, stored as 0.
    let pal = |p: usize| palette.map(|pl| pl.get(p).copied().unwrap_or(0));
    for i in 0..n {
        let (s, t) = (i * ch, i * 4);
        match kind {
            Some(6) => rgba[t..t + 4].copy_from_slice(&px[s..s + 4]),
            Some(2) => {
                rgba[t..t + 3].copy_from_slice(&px[s..s + 3]);
                rgba[t + 3] = 255;
            }
            Some(0) => {
                rgba[t..t + 3].fill(px[s]);
                rgba[t + 3] = 255;
            }
            Some(4) => {
                rgba[t..t + 3].fill(px[s]);
                rgba[t + 3] = px[s + 1];
            }
            _ => {
                let p = px[s] as usize;
                let no_palette = || "Cannot read properties of null (reading '0')".to_string();
                rgba[t] = pal(p * 3).ok_or_else(no_palette)?;
                rgba[t + 1] = pal(p * 3 + 1).ok_or_else(no_palette)?;
                rgba[t + 2] = pal(p * 3 + 2).ok_or_else(no_palette)?;
                rgba[t + 3] = match trns {
                    Some(tr) if p < tr.len() => tr[p],
                    _ => 255,
                };
            }
        }
    }
    Ok(Image {
        width,
        height,
        rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mugshots() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/doom/images/mugshot")
    }

    #[test]
    fn a_face_sprite_decodes_to_rgba() {
        let img = decode_png(&std::fs::read(mugshots().join("STFST01.png")).unwrap()).unwrap();
        assert_eq!((img.width, img.height), (24, 29));
        assert_eq!(img.rgba.len(), 24 * 29 * 4);
        let alpha_at = |x: usize, y: usize| img.rgba[(y * img.width + x) * 4 + 3];
        assert_eq!(
            alpha_at(0, 0),
            0,
            "the top-left corner around the face is transparent"
        );
        assert_eq!(alpha_at(12, 15), 255, "the middle of the face is opaque");
    }

    #[test]
    fn all_alpha_sprites_decode() {
        let mut files = 0;
        let mut decoded = 0;
        for e in std::fs::read_dir(mugshots()).unwrap() {
            let p = e.unwrap().path();
            if p.extension().is_some_and(|x| x == "png") {
                files += 1;
                if let Ok(img) = decode_png(&std::fs::read(&p).unwrap())
                    && img.width > 0
                    && img.height > 0
                    && img.rgba.len() == img.width * img.height * 4
                {
                    decoded += 1;
                }
            }
        }
        assert_eq!((files, decoded), (42, 42));
    }

    fn chunk(tag: &str, data: &[u8]) -> Vec<u8> {
        let mut b = (data.len() as u32).to_be_bytes().to_vec();
        b.extend_from_slice(tag.as_bytes());
        b.extend_from_slice(data);
        b.extend_from_slice(&[0; 4]);
        b
    }

    const SIGNATURE: [u8; 8] = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];

    #[test]
    fn unsupported_and_foreign_files_are_refused() {
        let mut ihdr = [0u8; 13];
        ihdr[..4].copy_from_slice(&2u32.to_be_bytes());
        ihdr[4..8].copy_from_slice(&2u32.to_be_bytes());
        ihdr[8] = 16;
        ihdr[9] = 6;
        let mut png = SIGNATURE.to_vec();
        png.extend(chunk("IHDR", &ihdr));
        png.extend(chunk("IEND", &[]));
        let msg = decode_png(&png).unwrap_err();
        assert!(msg.contains("unsupported PNG"), "{msg}");
        assert_eq!(decode_png(b"GIF89a....").unwrap_err(), "not a PNG");
        assert!(decode_png(b"\x89P").is_err());
    }

    /// A 2x2 image of `kind` whose raw scanlines (filter byte first) are `lines`.
    fn tiny(kind: u8, lines: &[u8], extra: &[(&str, &[u8])]) -> Vec<u8> {
        let mut ihdr = [0u8; 13];
        ihdr[..4].copy_from_slice(&2u32.to_be_bytes());
        ihdr[4..8].copy_from_slice(&2u32.to_be_bytes());
        ihdr[8] = 8;
        ihdr[9] = kind;
        let mut png = SIGNATURE.to_vec();
        png.extend(chunk("IHDR", &ihdr));
        for (tag, data) in extra {
            png.extend(chunk(tag, data));
        }
        png.extend(chunk(
            "IDAT",
            &miniz_oxide::deflate::compress_to_vec_zlib(lines, 6),
        ));
        png.extend(chunk("IEND", &[]));
        png
    }

    #[test]
    fn filters_palettes_and_short_data_read_as_3x_reads_them() {
        // Grey, Sub then Paeth: 10, 10+5; then Paeth over (10, 15).
        let img = decode_png(&tiny(0, &[1, 10, 5, 4, 1, 1], &[])).unwrap();
        let grey: Vec<u8> = img.rgba.chunks(4).map(|p| p[0]).collect();
        assert_eq!(grey, vec![10, 15, 11, 16]);
        // Data that ends early reads as zero.
        let img = decode_png(&tiny(0, &[0, 200], &[])).unwrap();
        let grey: Vec<u8> = img.rgba.chunks(4).map(|p| p[0]).collect();
        assert_eq!(grey, vec![200, 0, 0, 0]);
        // Palette with tRNS; index 1 is past the palette's end and reads as 0.
        let img = decode_png(&tiny(
            3,
            &[0, 0, 1, 0, 0, 0],
            &[("PLTE", &[1, 2, 3]), ("tRNS", &[9])],
        ))
        .unwrap();
        assert_eq!(&img.rgba[..8], &[1, 2, 3, 9, 0, 0, 0, 255]);
        // A palette image without a palette is refused.
        assert!(decode_png(&tiny(3, &[0, 0, 0, 0, 0, 0], &[])).is_err());
        // A broken zlib stream is refused.
        let mut png = tiny(0, &[0, 1, 2, 0, 3, 4], &[]);
        let at = png.windows(4).position(|w| w == b"IDAT").unwrap() + 4;
        png[at] = 0;
        assert!(decode_png(&png).is_err());
    }
}
