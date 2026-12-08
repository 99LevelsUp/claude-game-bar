//! Images as rows of glyph cells, with a per-image cache on disk.

use crate::host::Host;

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

/// The image at `file` as `rows` rows of cells at glyph `step`, transparent areas fitted against
/// `background`, or None when the file is missing or not an image. With a `canvas` the image is
/// drawn on it, so frames of different sizes come out at one scale.
pub fn rasterize<H: Host + ?Sized>(
    _host: &mut H,
    _file: &str,
    _rows: i64,
    _step: &str,
    _background: [f64; 3],
    _canvas: Option<Canvas>,
) -> Option<Vec<Vec<Cell>>> {
    todo!("ported from src/kit/raster/asset-raster.js")
}

/// The size in pixels of the PNG at `file`, from its header alone, or None.
pub fn image_size<H: Host + ?Sized>(_host: &mut H, _file: &str) -> Option<Canvas> {
    todo!("ported from src/kit/raster/asset-raster.js")
}

/// The canvas of a folder of frames: the widest and the tallest PNG in it, or None.
pub fn frame_canvas<H: Host + ?Sized>(_host: &mut H, _dir: &str) -> Option<Canvas> {
    todo!("ported from src/kit/raster/asset-raster.js")
}

/// One row of cells centred in exactly `width` columns on `background`, ending with the
/// attributes reset.
pub fn raster_line(_cells: &[Cell], _width: i64, _background: Background) -> String {
    todo!("ported from src/kit/raster/asset-raster.js")
}
