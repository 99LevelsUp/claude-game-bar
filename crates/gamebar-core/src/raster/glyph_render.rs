//! The converter from pixels to coloured glyph cells.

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
