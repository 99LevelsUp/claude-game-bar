//! The render of a session's skin, and what a drawn frame is made of: its text and the size it was
//! drawn for.

use gamebar_core::host::{Host, env_get};

use super::RenderInput;

/// Draws the session's skin with the metrics as they are now.
pub fn render(host: &mut dyn Host, mut input: RenderInput) -> Result<Vec<String>, String> {
    let show = input.show.take().ok_or("there is nothing to draw with")?;
    show.refresh(host, input)
}

/// The rows a skin gets of the `granted` ones: `GAMEBAR_MAX_ROWS` when that is a lower number.
pub fn rows_to_draw(host: &dyn Host, granted: u32) -> u32 {
    let own = env_get(host, "MAX_ROWS").and_then(|v| v.trim().parse().ok());
    own.filter(|n| *n > 0).map_or(granted, |n| granted.min(n))
}

/// A drawn frame, with the size it was drawn for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DrawnFrame {
    /// The lines, each ending in a newline.
    pub frame: String,
    pub columns: u32,
    pub rows: u32,
}

/// The frame's text: every line followed by a newline.
pub fn frame_text(lines: &[String]) -> String {
    let mut text = String::with_capacity(lines.iter().map(|l| l.len() + 1).sum());
    for line in lines {
        text.push_str(line);
        text.push('\n');
    }
    text
}
