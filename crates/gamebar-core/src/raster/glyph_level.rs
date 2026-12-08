//! The richest glyph step the terminal draws.

use crate::host::Host;

/// The step an image is drawn with: its own step, never above what the terminal draws.
pub fn effective_step<H: Host + ?Sized>(_host: &mut H, _image_step: Option<&str>) -> String {
    todo!("ported from src/kit/raster/glyph-level.js")
}
