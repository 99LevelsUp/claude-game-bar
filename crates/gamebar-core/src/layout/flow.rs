//! Which cell a child of a grid is in.

use super::Track;

/// The most tracks of one axis.
pub const MOST_TRACKS: usize = 3000;

/// The direction in which children without a cell follow each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flow {
    Down,
    Right,
    /// To the right, and on in the next row after this many columns.
    Rows(usize),
}

/// What a child asks for; the first track is 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wish {
    pub col: Option<usize>,
    pub row: Option<usize>,
    pub col_span: usize,
    pub row_span: usize,
}

impl Default for Wish {
    fn default() -> Wish {
        Wish {
            col: None,
            row: None,
            col_span: 1,
            row_span: 1,
        }
    }
}

/// The first track and the number of tracks along each axis, columns first.
pub type Cell = [(usize, usize); 2];

/// The tracks of both axes, columns first, and the cell of every child.
///
/// A grid with one column fills it downwards, one with one row fills it to the right, and one with
/// more columns goes on in the next row. Without `columns` and `rows` it is one column. A track
/// that children need and nobody defined is as large as its content, but the only one of its axis
/// takes all the room. None when the children need more than [`MOST_TRACKS`] tracks along an axis.
pub fn flow(
    columns: Option<&[Track]>,
    rows: Option<&[Track]>,
    wishes: &[Wish],
) -> Option<(Flow, [Vec<Track>; 2], Vec<Cell>)> {
    let flow = match (columns.map(<[_]>::len), rows.map(<[_]>::len)) {
        (None, Some(1)) | (Some(2..), Some(1)) => Flow::Right,
        (Some(n @ 2..), _) => Flow::Rows(n),
        _ => Flow::Down,
    };
    let (mut col, mut row) = (0, 0);
    let mut cells: Vec<Cell> = Vec::with_capacity(wishes.len());
    for wish in wishes {
        if let Flow::Rows(n) = flow
            && wish.col.is_none()
            && col > 0
            && col + wish.col_span > n
        {
            (col, row) = (0, row + 1);
        }
        let at = (wish.col.unwrap_or(col), wish.row.unwrap_or(row));
        cells.push([(at.0, wish.col_span), (at.1, wish.row_span)]);
        (col, row) = match flow {
            Flow::Down => (0, at.1 + wish.row_span),
            Flow::Right => (at.0 + wish.col_span, 0),
            Flow::Rows(_) => (at.0 + wish.col_span, at.1),
        };
    }
    if cells
        .iter()
        .flatten()
        .any(|(start, span)| start + span > MOST_TRACKS)
    {
        return None;
    }
    let tracks = [columns, rows].map(|defs| defs.unwrap_or_default().to_vec());
    let mut axis = 0;
    let tracks = tracks.map(|mut tracks| {
        let is_open = [columns, rows][axis].is_none();
        let needed = cells.iter().map(|c| c[axis].0 + c[axis].1).max();
        let along = usize::from(flow == Flow::Down);
        let needed = needed.unwrap_or(0);
        if is_open && needed <= 1 && axis != along {
            tracks.push(Track::Star(1.0));
        }
        while tracks.len() < needed {
            tracks.push(Track::Auto);
        }
        axis += 1;
        tracks
    });
    Some((flow, tracks, cells))
}

#[cfg(test)]
mod tests {
    use super::*;
    use Track::{Auto, Fixed, Star};

    fn at(
        columns: Option<&[Track]>,
        rows: Option<&[Track]>,
        wishes: &[Wish],
    ) -> Vec<(usize, usize)> {
        let (_, _, cells) = flow(columns, rows, wishes).unwrap();
        cells.iter().map(|c| (c[0].0, c[1].0)).collect()
    }

    #[test]
    fn children_follow_the_only_direction_there_is() {
        let three = [Wish::default(); 3];
        assert_eq!(at(None, None, &three), [(0, 0), (0, 1), (0, 2)]);
        assert_eq!(at(Some(&[Auto]), None, &three), [(0, 0), (0, 1), (0, 2)]);
        assert_eq!(at(None, Some(&[Auto]), &three), [(0, 0), (1, 0), (2, 0)]);
        assert_eq!(at(None, Some(&[Auto; 2]), &three), [(0, 0), (0, 1), (0, 2)]);
        assert_eq!(at(Some(&[Auto; 2]), None, &three), [(0, 0), (1, 0), (0, 1)]);
        let one_row = at(Some(&[Auto; 2]), Some(&[Auto]), &three);
        assert_eq!(one_row, [(0, 0), (1, 0), (2, 0)]);
    }

    #[test]
    fn a_child_follows_the_one_before_it() {
        let wide = Wish {
            col_span: 2,
            ..Wish::default()
        };
        let set = Wish {
            col: Some(2),
            row: Some(1),
            ..Wish::default()
        };
        let next = Wish::default();
        let columns = Some(&[Auto; 4][..]);
        assert_eq!(at(columns, None, &[wide, next]), [(0, 0), (2, 0)]);
        assert_eq!(
            at(columns, None, &[set, next, next]),
            [(2, 1), (3, 1), (0, 2)]
        );
        // One that does not fit in what is left of a row starts the next one.
        assert_eq!(
            at(columns, None, &[wide, next, wide]),
            [(0, 0), (2, 0), (0, 1)]
        );
    }

    #[test]
    fn tracks_that_nobody_defined_are_made() {
        let of = |columns, rows, count| flow(columns, rows, &vec![Wish::default(); count]);
        let tracks = |columns, rows, count| of(columns, rows, count).unwrap().1;
        assert_eq!(tracks(None, None, 2), [vec![Star(1.0)], vec![Auto, Auto]]);
        assert_eq!(
            tracks(Some(&[Fixed(3); 2]), None, 2),
            [vec![Fixed(3); 2], vec![Star(1.0)]]
        );
        assert_eq!(
            tracks(Some(&[Fixed(3); 2]), None, 3),
            [vec![Fixed(3); 2], vec![Auto; 2]]
        );
        assert_eq!(
            tracks(None, Some(&[Star(1.0)]), 2),
            [vec![Auto; 2], vec![Star(1.0)]]
        );
    }
}
