//! What the host writes over a skin's surface: an error in one row, and a mark in the last cell,
//! which is the host's own.

use super::{Cell, Cells, Ink, Rgba, Shown, printable};
use crate::text::{Ellipsis, cut};

const RED: Rgba = Rgba::opaque([255, 85, 85]);
const YELLOW: Rgba = Rgba::opaque([241, 250, 140]);

impl Cells {
    fn write_over(&mut self, x: usize, y: usize, width: usize, text: &str, color: Rgba) {
        self.look_through(None);
        for x in x..self.width.min(x + width) {
            if let Some(i) = self.index(x, y) {
                self.erase(i);
                self.cells[i] = Cell::default();
            }
        }
        let ink = Ink {
            color: Some(color),
            ..Ink::default()
        };
        self.draw(x, y, text, &ink);
    }

    /// The first row below everything that is drawn; None when there is none.
    fn free_row(&self) -> Option<usize> {
        let is_used = |cell: &Cell| cell.shown != Shown::Nothing || cell.ground.is_some();
        let used = self.cells.iter().rposition(is_used);
        let row = used.map_or(0, |i| i / self.width + 1);
        (row < self.height).then_some(row)
    }

    /// Writes `text` below what is drawn, or over the last row when there is no room.
    pub fn add_error(&mut self, text: &str) {
        let last = self.height.saturating_sub(1);
        self.write_error(self.free_row().unwrap_or(last), text);
    }

    /// Writes `text` over the whole row `y`, cut before the host's own cell and one beside it.
    pub fn write_error(&mut self, y: usize, text: &str) {
        let text = printable(text, self.joined);
        let text = cut(&text, self.width.saturating_sub(2), Ellipsis::Right);
        self.write_over(0, y, self.width, &text, RED);
    }

    /// Takes away the rows below everything that is drawn, down to `least` rows.
    pub fn leave_out_free_rows(&mut self, least: usize) {
        let used = self.free_row().unwrap_or(self.height);
        self.height = used.max(least).min(self.height);
        self.cells.truncate(self.width * self.height);
    }

    /// Marks the last cell of the last row: something is wrong.
    pub fn mark_error(&mut self) {
        self.mark("!", RED);
    }

    /// Marks the same cell: a development build draws.
    pub fn mark_development(&mut self) {
        self.mark("d", YELLOW);
    }

    fn mark(&mut self, text: &str, color: Rgba) {
        if let (Some(x), Some(y)) = (self.width.checked_sub(1), self.height.checked_sub(1)) {
            self.write_over(x, y, 1, text, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{strip_ansi, vlen};

    fn plain(cells: &Cells) -> Vec<String> {
        cells.lines().iter().map(|line| strip_ansi(line)).collect()
    }

    fn filled(width: usize, height: usize) -> Cells {
        let mut cells = Cells::new(width, height);
        for y in 0..height {
            cells.draw(0, y, &"🖤".repeat(width / 2), &Ink::default());
        }
        cells
    }

    #[test]
    fn the_mark_takes_the_last_cell_and_what_it_cuts_in_half() {
        let mut cells = filled(6, 2);
        cells.mark_error();
        assert_eq!(plain(&cells), ["🖤🖤🖤", "🖤🖤 !"]);
        assert!(cells.lines()[1].contains("38;2;255;85;85"));
        for (width, height) in [(0, 0), (0, 3), (3, 0)] {
            let mut none = Cells::new(width, height);
            none.mark_error();
            none.write_error(0, "x");
            assert!(plain(&none).concat().is_empty());
        }
    }

    #[test]
    fn rows_below_what_is_drawn_can_be_left_out() {
        let mut cells = Cells::new(4, 5);
        cells.fill(0, 1, 1, 1, RED);
        cells.leave_out_free_rows(0);
        assert_eq!((cells.height(), cells.lines().len()), (2, 2));
        cells.leave_out_free_rows(4);
        assert_eq!(cells.height(), 2);
        cells.mark_error();
        assert_eq!(plain(&cells), ["    ", "   !"]);
        let rows = |least| {
            let mut empty = Cells::new(4, 5);
            empty.leave_out_free_rows(least);
            empty.lines().len()
        };
        assert_eq!((rows(0), rows(1)), (0, 1));
    }

    #[test]
    fn an_error_is_clean_and_leaves_room_for_the_mark() {
        let mut cells = filled(12, 2);
        cells.write_error(1, "a\x1b[31mb\nc and more");
        cells.mark_error();
        let lines = plain(&cells);
        assert_eq!(lines[0], "🖤".repeat(6));
        assert_eq!(lines[1], "a\u{fffd}[31mb\u{fffd}c… !");
        assert_eq!(vlen(&lines[1]), 12);
    }

    #[test]
    fn an_error_goes_below_what_is_drawn_while_there_is_room() {
        let mut cells = Cells::new(8, 3);
        cells.add_error("one");
        cells.fill(2, 1, 1, 1, RED);
        cells.add_error("two");
        cells.add_error("three");
        let trimmed = plain(&cells).join("|").replace(' ', "");
        assert_eq!(trimmed, "one||three");
    }
}
