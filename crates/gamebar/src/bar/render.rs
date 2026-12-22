//! What a drawn frame is made of: its text and the size it was drawn for.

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
