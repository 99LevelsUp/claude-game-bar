//! The sizes of the tracks along one axis.
//!
//! Fixed tracks have their size, tracks sized by content their natural one, and shares divide what
//! is left strictly by weight, so that two equal ones keep what is between them in the middle. In
//! a shorter room the tracks sized by content shrink toward their minimum, those that may grow
//! first: a bar narrows before the value beside it is cut. In a longer one without shares, those
//! that may grow take the rest.

use std::ops::Range;

/// How one track is sized.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Track {
    /// By its content.
    Auto,
    Fixed(usize),
    /// A share of the rest, by weight.
    Star(f64),
}

/// The room something needs along the axis.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Claim {
    pub min: usize,
    pub nat: usize,
    /// How far it may grow; `usize::MAX` for as far as there is room.
    pub max: usize,
    /// Its weight among those that grow; 0 for one that does not.
    pub grow: f64,
}

impl Claim {
    fn cover(&mut self, other: Claim) {
        self.min = self.min.max(other.min);
        self.nat = self.nat.max(other.nat);
        self.max = self.max.max(other.max);
        self.grow = self.grow.max(other.grow);
    }
}

/// Something that lies in the tracks from `start` on.
#[derive(Clone, Copy, Debug)]
pub struct Item {
    pub start: usize,
    pub span: usize,
    /// None when it was dropped.
    pub claim: Option<Claim>,
}

#[derive(Clone, Copy, Debug)]
struct State {
    track: Track,
    claim: Claim,
    /// Whether it is not there, nor the gap beside it.
    is_gone: bool,
}

/// Where a track lies.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Place {
    pub at: usize,
    pub size: usize,
}

/// The tracks of one axis with what their content needs.
#[derive(Debug)]
pub struct Axis {
    tracks: Vec<State>,
    /// What lies over several tracks with a share among them: the tracks, and what it needs. How
    /// much of that the shares must give depends on the sizes that the other tracks get.
    spans: Vec<(Range<usize>, Claim)>,
    /// The room between two tracks.
    gap: usize,
}

/// More room than any surface has; needs are not added up beyond it.
const MOST: usize = 10_000;
/// How many sizes of the tracks beside the shares are tried at most.
const TRIES: usize = 32;

/// `room` divided by weight, rounded down, with what remains going to the first ones.
fn shares(room: usize, weights: &[f64]) -> Vec<usize> {
    let total: f64 = weights.iter().sum();
    let mut out: Vec<usize> = weights
        .iter()
        .map(|w| (room as f64 * w / total) as usize)
        .collect();
    let mut left = room.saturating_sub(out.iter().sum());
    for share in &mut out {
        if left == 0 {
            break;
        }
        *share += 1;
        left -= 1;
    }
    out
}

/// What several shares beside each other need together.
type Span = (Range<usize>, usize);

/// A room whose shares give everyone at least its need, and hardly more.
fn room_for(needs: &[(f64, usize)], spans: &[Span]) -> usize {
    let weights: Vec<f64> = needs.iter().map(|n| n.0).collect();
    let total: f64 = weights.iter().sum();
    let exact = needs.iter().map(|(w, need)| *need as f64 / w * total);
    let mut weight = vec![0.0];
    for w in &weights {
        weight.push(weight[weight.len() - 1] + w);
    }
    let of_spans = spans.iter().map(|(all, need)| {
        // Exact for one over all of them, which rounding would make larger.
        let is_all = all.len() == needs.len();
        let part = if is_all {
            total
        } else {
            weight[all.end] - weight[all.start]
        };
        (*need as f64 / part * total, all.len() as f64 / part * total)
    });
    let exact = exact.zip(needs.iter().map(|(w, _)| total / w));
    // The least it can be, and the most: rounding down takes less than one from each.
    let (least, most) = exact
        .chain(of_spans.filter(|(least, _)| *least > 0.0))
        .fold((0.0, 0.0), |(least, most): (f64, f64), (exact, lost)| {
            (least.max(exact), most.max(exact + lost))
        });
    let is_enough = |room: usize| {
        let given = shares(room, &weights);
        let mut sum = vec![0];
        for share in &given {
            sum.push(sum[sum.len() - 1] + share);
        }
        let has_all = |(all, need): &Span| sum[all.end] - sum[all.start] >= *need;
        given.iter().zip(needs).all(|(share, n)| *share >= n.1) && spans.iter().all(has_all)
    };
    let (mut least, mut room) = ((least as usize).min(MOST), (most as usize + 1).min(MOST));
    if is_enough(least) {
        return least;
    }
    // Neither is `least` enough nor, but for the limit, is `room` too little. One more can take a
    // cell from a later share, so a room a little smaller may do too.
    while room - least > 1 {
        let middle = least.midpoint(room);
        if is_enough(middle) {
            room = middle;
        } else {
            least = middle;
        }
    }
    room
}

/// Adds `more` to the sizes, each by the same share of its range; what rounding leaves goes to the
/// one that is least filled, the earliest of equals.
fn fill(sizes: &mut [usize], ranges: &[usize], more: usize) {
    let total: usize = ranges.iter().sum();
    if total == 0 {
        return;
    }
    let more = more.min(total);
    let mut given: Vec<usize> = ranges.iter().map(|r| r * more / total).collect();
    let mut left = more - given.iter().sum::<usize>();
    while left > 0 {
        let open = (0..ranges.len()).filter(|&i| given[i] < ranges[i]);
        let filled = |i: usize| given[i] as f64 / ranges[i] as f64;
        let Some(least) = open.min_by(|&a, &b| filled(a).total_cmp(&filled(b))) else {
            break;
        };
        given[least] += 1;
        left -= 1;
    }
    for (size, more) in sizes.iter_mut().zip(given) {
        *size += more;
    }
}

impl Axis {
    pub fn new(tracks: &[Track], gap: usize, items: &[Item]) -> Axis {
        let mut had = vec![(false, false); tracks.len()];
        for item in items {
            for (has_item, has_living) in &mut had[item.start..item.start + item.span] {
                *has_item = true;
                *has_living |= item.claim.is_some();
            }
        }
        let states = tracks.iter().map(|&track| State {
            track,
            claim: match track {
                Track::Fixed(n) => Claim {
                    min: n,
                    nat: n,
                    max: n,
                    grow: 0.0,
                },
                _ => Claim::default(),
            },
            is_gone: false,
        });
        let mut axis = Axis {
            tracks: states.collect(),
            spans: Vec::new(),
            gap,
        };
        let mut items: Vec<_> = items
            .iter()
            .filter_map(|i| Some((i.start, i.span, i.claim?)))
            .collect();
        // What covers more tracks adds only what the others do not need already. The rest of the
        // order is there to be the same whatever the order of the children.
        items.sort_by_key(|(start, span, claim)| (*span, *start, claim.min, claim.nat));
        for (start, span, claim) in items {
            axis.claim(start..start + span, claim);
        }
        for (state, (has_item, has_living)) in axis.tracks.iter_mut().zip(had) {
            state.is_gone = match state.track {
                Track::Auto => state.claim.nat == 0,
                Track::Fixed(_) => has_item && !has_living,
                // The share stays, or what is between two of them would move.
                Track::Star(_) => false,
            };
        }
        axis
    }

    /// Takes in what an item over the tracks `range` needs.
    fn claim(&mut self, range: Range<usize>, claim: Claim) {
        let gaps = self.gap * (range.len() - 1);
        let tracks = &mut self.tracks[range.clone()];
        if let [one] = tracks {
            if !matches!(one.track, Track::Fixed(_)) {
                one.claim.cover(claim);
            }
            return;
        }
        // The shares take all of what the other tracks lack.
        if tracks.iter().any(|s| matches!(s.track, Track::Star(_))) {
            self.spans.push((range, claim));
            return;
        }
        let lacking = |need: usize, of: fn(&Claim) -> usize| {
            need.saturating_sub(
                tracks
                    .iter()
                    .fold(gaps, |a, s| a.saturating_add(of(&s.claim))),
            )
        };
        let (min, nat) = (lacking(claim.min, |c| c.min), lacking(claim.nat, |c| c.nat));
        let is_open = |s: &&mut State| s.track == Track::Auto;
        let mut open: Vec<_> = tracks.iter_mut().filter(is_open).collect();
        if open.is_empty() {
            return;
        }
        let equal = vec![1.0; open.len()];
        let (min, nat) = (shares(min, &equal), shares(nat, &equal));
        for (state, (min, nat)) in open.iter_mut().zip(min.into_iter().zip(nat)) {
            let c = &mut state.claim;
            c.min += min;
            c.nat = (c.nat + nat).max(c.min);
            c.max = c
                .max
                .max(c.nat)
                .max(if claim.grow > 0.0 { claim.max } else { 0 });
            c.grow = c.grow.max(claim.grow);
        }
        // A track that is still empty takes its gap with it.
        let is_there = |s: &&State| s.track != Track::Auto || s.claim.nat > 0;
        let there = tracks.iter().filter(is_there).count();
        let gaps = self.gap * there.saturating_sub(1);
        let have = |of: fn(&Claim) -> usize| tracks.iter().fold(gaps, |a, s| a + of(&s.claim));
        let min = claim.min.saturating_sub(have(|c| c.min));
        let nat = claim.nat.saturating_sub(have(|c| c.nat));
        if let Some(first) = tracks.iter_mut().find(|s| s.track == Track::Auto) {
            let c = &mut first.claim;
            c.min += min;
            c.nat = (c.nat + nat).max(c.min);
            c.max = c.max.max(c.nat);
        }
    }

    fn gaps(&self) -> usize {
        let there = self.tracks.iter().filter(|s| !s.is_gone).count();
        self.gap * there.saturating_sub(1)
    }

    /// The room for the shares when everything needs what `of` says and the other tracks have the
    /// sizes `plain`, by their numbers among all tracks.
    fn stars(&self, plain: &[usize], of: fn(&Claim) -> usize) -> usize {
        // How many shares, living tracks and cells of the others come before each track.
        let mut before = vec![(0, 0, 0)];
        let mut needs = Vec::new();
        for (state, size) in self.tracks.iter().zip(plain) {
            let (mut stars, mut there, mut cells) = before[before.len() - 1];
            if let Track::Star(weight) = state.track {
                needs.push((weight, of(&state.claim)));
                stars += 1;
            } else {
                cells += size;
            }
            there += usize::from(!state.is_gone);
            before.push((stars, there, cells));
        }
        if needs.is_empty() {
            return 0;
        }
        let spans = self.spans.iter().map(|(range, claim)| {
            let (first, end) = (before[range.start], before[range.end]);
            let have = self.gap * (end.1 - first.1 - 1) + end.2 - first.2;
            (first.0..end.0, of(claim).saturating_sub(have))
        });
        room_for(&needs, &spans.collect::<Vec<_>>())
    }

    /// The living tracks that are not shares.
    fn plain(&self) -> impl Iterator<Item = (usize, &State)> {
        let all = self.tracks.iter().enumerate();
        all.filter(|(_, s)| !s.is_gone && !matches!(s.track, Track::Star(_)))
    }

    fn total(&self, of: fn(&Claim) -> usize) -> usize {
        let mut plain = vec![0; self.tracks.len()];
        for (i, state) in self.plain() {
            plain[i] = of(&state.claim);
        }
        let all = plain.iter().fold(self.gaps(), |a, n| a.saturating_add(*n));
        // As sizes of cells they are no larger than this.
        plain.iter_mut().for_each(|n| *n = (*n).min(MOST));
        let all = all.saturating_add(self.stars(&plain, of));
        if all > MOST { usize::MAX } else { all }
    }

    /// The least room in which nothing is cut.
    pub fn min(&self) -> usize {
        let mut room = self.total(|c| c.min).min(self.nat());
        if self.spans.is_empty() {
            return room;
        }
        // Shares need less for what lies over other tracks too when those are larger than they must.
        let fits = |room: usize| {
            let inner = room.checked_sub(self.gaps());
            inner.is_some_and(|inner| self.fit(inner).is_some())
        };
        let mut less = 0;
        while room - less > 1 {
            let middle = less.midpoint(room);
            if fits(middle) {
                room = middle;
            } else {
                less = middle;
            }
        }
        room
    }

    /// The sizes of the tracks that are no shares, by their numbers among all: the largest that
    /// leave the shares enough of `room`. None when there are no such sizes.
    fn fit(&self, room: usize) -> Option<Vec<usize>> {
        let (plain, claims): (Vec<_>, Vec<_>) = self.plain().map(|(i, s)| (i, s.claim)).unzip();
        let least: usize = claims.iter().map(|c| c.min).sum();
        let mut most = room;
        for _ in 0..TRIES {
            let mut sizes = vec![0; self.tracks.len()];
            for (&i, size) in plain.iter().zip(shrink(&claims, most)) {
                sizes[i] = size;
            }
            let stars = self.stars(&sizes, |c| c.min);
            if sizes.iter().sum::<usize>() + stars <= room {
                return Some(sizes);
            }
            // Smaller ones leave the shares more to give, so nothing over this fits.
            let next = room.checked_sub(stars)?;
            if next < least || next >= most {
                return None;
            }
            most = next;
        }
        None
    }

    pub fn nat(&self) -> usize {
        self.total(|c| c.nat).min(MOST)
    }

    /// The most room it makes use of.
    pub fn max(&self) -> usize {
        if self
            .tracks
            .iter()
            .any(|s| matches!(s.track, Track::Star(_)))
        {
            return usize::MAX;
        }
        self.total(|c| c.max)
    }

    /// The place of every track in `room`. What does not fit is cut off at its end.
    pub fn solve(&self, room: usize) -> Vec<Place> {
        let inner = room.saturating_sub(self.gaps());
        let (plain, claims): (Vec<_>, Vec<_>) = self.plain().map(|(i, s)| (i, s.claim)).unzip();
        let stars: Vec<_> = (0..self.tracks.len())
            .filter(|&i| matches!(self.tracks[i].track, Track::Star(_)))
            .collect();
        let mut sizes = vec![0; self.tracks.len()];
        let mut left;
        if stars.is_empty() {
            let shrunk = shrink(&claims, inner);
            left = inner.saturating_sub(shrunk.iter().sum());
            for ((&i, size), more) in plain.iter().zip(&shrunk).zip(grow(&claims, &shrunk, left)) {
                sizes[i] = size + more;
            }
        } else {
            if let Some(found) = self.fit(inner) {
                sizes = found;
            } else {
                for (&i, claim) in plain.iter().zip(&claims) {
                    sizes[i] = claim.min;
                }
            }
            left = inner.saturating_sub(sizes.iter().sum());
            let weights: Vec<_> = stars
                .iter()
                .map(|&i| match self.tracks[i].track {
                    Track::Star(w) => w,
                    _ => 0.0,
                })
                .collect();
            for (&i, share) in stars.iter().zip(shares(left, &weights)) {
                sizes[i] = share;
            }
        }
        left = room;
        let mut at = 0;
        let mut is_first = true;
        sizes
            .into_iter()
            .zip(&self.tracks)
            .map(|(size, state)| {
                if state.is_gone {
                    return Place { at, size: 0 };
                }
                if !std::mem::take(&mut is_first) {
                    let gap = self.gap.min(left);
                    at += gap;
                    left -= gap;
                }
                let size = size.min(left);
                let place = Place { at, size };
                at += size;
                left -= size;
                place
            })
            .collect()
    }

    /// The room of the tracks from `start` on, with the gaps between them.
    pub fn cell(&self, places: &[Place], start: usize, span: usize) -> Place {
        let tracks = &places[start..start + span];
        // A share without a cell of its own still has its gap.
        let states = self.tracks[start..].iter();
        let mut there = tracks.iter().zip(states).filter(|(_, s)| !s.is_gone);
        let mut there = there.by_ref().map(|(p, _)| p);
        let Some(first) = there.next() else {
            return tracks[0];
        };
        let last = there.next_back().unwrap_or(first);
        Place {
            at: first.at,
            size: last.at + last.size - first.at,
        }
    }
}

/// The natural sizes, or less when `room` is short of them: those that grow give first.
fn shrink(claims: &[Claim], room: usize) -> Vec<usize> {
    let nat = claims.iter().fold(0usize, |a, c| a.saturating_add(c.nat));
    if room >= nat {
        return claims.iter().map(|c| c.nat).collect();
    }
    let mut sizes: Vec<usize> = claims.iter().map(|c| c.min).collect();
    let mut left = room.saturating_sub(sizes.iter().sum());
    for is_growing in [false, true] {
        let ranges: Vec<usize> = claims
            .iter()
            .map(|c| {
                if (c.grow > 0.0) == is_growing {
                    c.nat - c.min
                } else {
                    0
                }
            })
            .collect();
        fill(&mut sizes, &ranges, left);
        left = left.saturating_sub(ranges.iter().sum());
    }
    sizes
}

/// What each takes of `room` over its size: those that grow, by weight, up to their maximum.
fn grow(claims: &[Claim], sizes: &[usize], mut room: usize) -> Vec<usize> {
    let mut more = vec![0; claims.len()];
    // Every round but the last one fills at least one of them up.
    for _ in 0..=claims.len() {
        let open: Vec<usize> = (0..claims.len())
            .filter(|&i| claims[i].grow > 0.0 && sizes[i] + more[i] < claims[i].max)
            .collect();
        if open.is_empty() || room == 0 {
            break;
        }
        let weights: Vec<f64> = open.iter().map(|&i| claims[i].grow).collect();
        for (&i, share) in open.iter().zip(shares(room, &weights)) {
            let share = share.min(claims[i].max - sizes[i] - more[i]);
            more[i] += share;
            room -= share;
        }
    }
    more
}

#[cfg(test)]
mod tests {
    use super::*;
    use Track::{Auto, Fixed, Star};

    fn claim(min: usize, nat: usize) -> Claim {
        Claim {
            min,
            nat,
            max: nat,
            grow: 0.0,
        }
    }

    fn growing(min: usize, nat: usize, max: usize, grow: f64) -> Claim {
        Claim {
            min,
            nat,
            max,
            grow,
        }
    }

    fn one_each(claims: &[Claim]) -> Vec<Item> {
        let all = claims.iter().enumerate();
        all.map(|(start, &claim)| Item {
            start,
            span: 1,
            claim: Some(claim),
        })
        .collect()
    }

    fn sizes(axis: &Axis, room: usize) -> Vec<usize> {
        axis.solve(room).iter().map(|p| p.size).collect()
    }

    #[test]
    fn shares_divide_the_rest_and_the_remainder_goes_to_the_left() {
        let tracks = [Auto, Star(1.0), Star(2.0), Fixed(10)];
        let axis = Axis::new(&tracks, 0, &one_each(&[claim(1, 7)]));
        assert_eq!(sizes(&axis, 60), [7, 15, 28, 10]);
        assert_eq!(sizes(&axis, 61), [7, 15, 29, 10]);
        for room in 0..200 {
            let total: usize = sizes(&axis, room).iter().sum();
            assert_eq!(total, room, "{room}");
        }
    }

    #[test]
    fn equal_shares_keep_the_middle_in_the_middle() {
        let tracks = [Star(1.0), Auto, Star(1.0)];
        let items = one_each(&[claim(3, 30), claim(4, 10), claim(1, 5)]);
        let axis = Axis::new(&tracks, 0, &items);
        assert_eq!(sizes(&axis, 50), [20, 10, 20]);
        // The middle gives way only when a side would get less than it must have.
        assert_eq!(sizes(&axis, 14), [3, 8, 3]);
        assert_eq!((axis.min(), axis.nat()), (10, 70));
    }

    #[test]
    fn what_grows_shrinks_first() {
        let bar = growing(2, 10, usize::MAX, 1.0);
        let axis = Axis::new(&[Auto; 3], 1, &one_each(&[claim(2, 6), bar, claim(4, 8)]));
        assert_eq!(sizes(&axis, 40), [6, 24, 8]);
        assert_eq!(sizes(&axis, 26), [6, 10, 8]);
        assert_eq!(sizes(&axis, 20), [6, 4, 8]);
        assert_eq!(sizes(&axis, 14), [4, 2, 6]);
        assert_eq!(sizes(&axis, 10), [2, 2, 4]);
        // Past the minimum the end is cut off.
        assert_eq!(sizes(&axis, 7), [2, 2, 1]);
        assert_eq!(sizes(&axis, 3), [2, 0, 0]);
    }

    #[test]
    fn growing_ends_at_the_maximum_and_the_rest_goes_on() {
        let items = one_each(&[growing(1, 1, 5, 1.0), growing(1, 1, usize::MAX, 1.0)]);
        let axis = Axis::new(&[Auto; 2], 0, &items);
        assert_eq!(sizes(&axis, 30), [5, 25]);
        let axis = Axis::new(&[Auto; 1], 0, &one_each(&[claim(1, 3)]));
        assert_eq!(sizes(&axis, 30), [3]);
    }

    #[test]
    fn a_wide_item_adds_what_its_tracks_lack() {
        let mut items = one_each(&[claim(1, 2), claim(1, 3)]);
        items.push(Item {
            start: 0,
            span: 2,
            claim: Some(claim(4, 11)),
        });
        let axis = Axis::new(&[Auto; 2], 1, &items);
        assert_eq!(sizes(&axis, 80), [5, 5]);
        assert_eq!((axis.min(), axis.nat()), (4, 11));
        assert_eq!(axis.cell(&axis.solve(80), 0, 2), Place { at: 0, size: 11 });
        // A share takes it whole.
        let axis = Axis::new(&[Auto, Star(1.0)], 1, &items);
        assert_eq!(axis.nat(), 11);
        assert_eq!(sizes(&axis, 20), [2, 17]);
    }

    #[test]
    fn a_track_without_content_takes_its_gap_with_it() {
        let gone = |track| {
            let mut items = one_each(&[claim(1, 2), claim(1, 3), claim(1, 4)]);
            items[1].claim = None;
            let axis = Axis::new(&[Auto, track, Auto], 3, &items);
            let places = axis.solve(80);
            places.iter().map(|p| (p.at, p.size)).collect::<Vec<_>>()
        };
        assert_eq!(gone(Auto), [(0, 2), (2, 0), (5, 4)]);
        assert_eq!(gone(Fixed(6)), [(0, 2), (2, 0), (5, 4)]);
        assert_eq!(gone(Star(1.0)), [(0, 2), (5, 68), (76, 4)]);
    }

    #[test]
    fn a_span_over_a_share_and_an_empty_track_has_no_gap_for_it() {
        let claim = Claim {
            min: 5,
            nat: 5,
            max: 5,
            grow: 0.0,
        };
        let item = Item {
            start: 0,
            span: 2,
            claim: Some(claim),
        };
        let axis = Axis::new(&[Track::Auto, Track::Star(1.0)], 1, &[item]);
        assert_eq!((axis.min(), axis.nat()), (5, 5));
        assert_eq!(axis.solve(5)[1].size, 5);
    }

    #[test]
    fn a_room_of_shares_is_enough() {
        for needs in [[1, 9, 3], [5, 5, 5], [0, 0, 7], [13, 2, 11]] {
            let weights = [1.0, 2.0, 1.5];
            let both: Vec<_> = weights.into_iter().zip(needs).collect();
            let is_enough = |room| {
                shares(room, &weights)
                    .iter()
                    .zip(needs)
                    .all(|(s, n)| *s >= n)
            };
            let room = room_for(&both, &[]);
            assert!(is_enough(room), "{needs:?}");
        }
        assert_eq!(room_for(&[(1.0, 5), (1.0, 3)], &[]), 10);
        assert!(room_for(&[(0.001, 10_000), (1000.0, 1)], &[]) <= MOST + 3);
        // Together they need what lies over them, whatever each weighs.
        let two = [(1.0, 0), (9.0, 0)];
        assert_eq!(room_for(&two, &[(0..2, 10)]), 10);
        assert_eq!(room_for(&two, &[(1..2, 9)]), 10);
        assert_eq!(room_for(&two, &[(0..1, 2), (0..2, 5)]), 20);
        // What is left by rounding goes to the first ones, so the last two need a little more.
        assert_eq!(room_for(&[(1.0, 0); 3], &[(1..3, 3)]), 5);
        assert_eq!(room_for(&[(1.0, 0); 12], &[(10..12, 1)]), 11);
        assert_eq!(room_for(&[(1.0, 0); 10], &[(5..10, 6)]), 16);
    }

    #[test]
    fn a_track_takes_what_the_share_beside_it_need_not_give() {
        let tracks = [Auto, Star(1.0), Star(1.0)];
        let item = |start, span, (min, nat)| Item {
            start,
            span,
            claim: Some(claim(min, nat)),
        };
        let items = [item(0, 1, (1, 10)), item(0, 2, (9, 9)), item(2, 1, (2, 2))];
        let axis = Axis::new(&tracks, 0, &items);
        assert_eq!(axis.min(), 11);
        assert_eq!(sizes(&axis, 11), [7, 2, 2]);
        // In less the track keeps to its minimum.
        assert_eq!(sizes(&axis, 10), [1, 5, 4]);
    }

    /// What is wrong with a grid that has two items.
    fn wrong(tracks: &[Track], gap: usize, items: [Item; 2]) -> Option<String> {
        let axis = Axis::new(tracks, gap, &items);
        let other = Axis::new(tracks, gap, &[items[1], items[0]]);
        let (min, nat) = (axis.min(), axis.nat());
        if min > nat {
            return Some(format!("min {min} over nat {nat}"));
        }
        if (min, nat) != (other.min(), other.nat()) {
            return Some("the order of the items matters".into());
        }
        // The cells that several shares leave over go to the first ones, so that the others can have
        // less in more room.
        let shares = tracks.iter().filter(|t| matches!(t, Star(_))).count();
        let is_asked = |room: &usize| shares < 2 || *room == min || *room == nat;
        for room in (min..=nat + 3).filter(is_asked) {
            let places = axis.solve(room);
            for Item { start, span, claim } in items {
                // Tracks of a fixed size give no more than that.
                let there = &tracks[start..start + span];
                if there.iter().all(|t| matches!(t, Fixed(_))) {
                    continue;
                }
                let claim = claim.unwrap_or_default();
                let need = if room == nat { claim.nat } else { claim.min };
                let has = axis.cell(&places, start, span).size;
                if has < need {
                    return Some(format!(
                        "{has} for {need} in {room}, {min} to {nat}: {places:?}"
                    ));
                }
            }
        }
        None
    }

    #[test]
    fn every_small_grid_gives_its_items_what_it_says() {
        for count in 1..=4 {
            let kinds: &[Track] = match count {
                4 => &[Auto, Star(1.0)],
                _ => &[Auto, Fixed(2), Star(1.0), Star(3.0)],
            };
            let ranges = |count| (0..count).flat_map(move |s| (1..=count - s).map(move |n| (s, n)));
            for code in 0..kinds.len().pow(count as u32) {
                let kind = |i| kinds[code / kinds.len().pow(i as u32) % kinds.len()];
                let tracks: Vec<Track> = (0..count).map(kind).collect();
                for ((s1, n1), (s2, n2)) in
                    ranges(count).flat_map(|a| ranges(count).map(move |b| (a, b)))
                {
                    for (c1, c2) in [((1, 5), (5, 5)), ((2, 2), (1, 3)), ((5, 5), (5, 5))] {
                        for gap in 0..=1 {
                            let item = |start, span, (min, nat)| Item {
                                start,
                                span,
                                claim: Some(claim(min, nat)),
                            };
                            let items = [item(s1, n1, c1), item(s2, n2, c2)];
                            if let Some(what) = wrong(&tracks, gap, items) {
                                panic!("{what}\n{tracks:?} gap {gap} {items:?}");
                            }
                        }
                    }
                }
            }
        }
    }
}
