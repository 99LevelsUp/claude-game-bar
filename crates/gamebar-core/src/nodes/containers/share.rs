//! Sharing room among children along one axis.
//!
//! Each child is { min, nat, max, grow, step }. When the room is short of the natural sizes, the
//! children with `grow` give it first, down to their minimum, and only then do the others shrink: a
//! bar narrows before the value beside it takes its short form. Within each group every child
//! shrinks toward its minimum by the same share of its own range; a stepped child rounds down to a
//! whole step; columns left over go one by one to the earliest children that can take them. When
//! there is room to spare, children with `grow` take it by weight, each up to its `max`.

// `!(a > b)` is kept where the JavaScript wrote it: it is true for NaN, which `a <= b` is not.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

/// One child's claim on the room.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Claim {
    pub min: f64,
    pub nat: f64,
    pub max: f64,
    pub grow: f64,
    /// 0 when the child has no step.
    pub step: f64,
}

pub fn sum(xs: impl IntoIterator<Item = f64>) -> f64 {
    xs.into_iter().fold(0.0, |a, b| a + b)
}

fn snap(k: &Claim, v: f64) -> f64 {
    if !(k.step > 1.0) {
        return v;
    }
    k.min + ((v - k.min) / k.step).floor() * k.step
}

pub fn share(kids: &[Claim], room: f64) -> Vec<f64> {
    let nat = sum(kids.iter().map(|k| k.nat));
    if room >= nat {
        let mut out: Vec<f64> = kids.iter().map(|k| k.nat).collect();
        let mut left = room - nat;
        let stepped = |i: usize| kids[i].step > 1.0;
        // Children that grow in whole steps (a meter's gaps) are served after the others, a step
        // at a time, the least grown first: shared by weight, their columns would be rounded away.
        let weight = |i: usize, out: &[f64]| {
            if kids[i].grow > 0.0 && !stepped(i) && out[i] < kids[i].max {
                kids[i].grow
            } else {
                0.0
            }
        };
        let mut guard = 0;
        while left > 0.0 && guard < 64 {
            let open: Vec<usize> = (0..kids.len()).filter(|&i| weight(i, &out) > 0.0).collect();
            if open.is_empty() {
                break;
            }
            let total = sum(open.iter().map(|&i| weight(i, &out)));
            let mut given = 0.0;
            for &i in &open {
                let want = ((left * weight(i, &out)) / total).floor();
                let add = want.min(kids[i].max - out[i]);
                out[i] = snap(&kids[i], out[i] + add);
                given += add;
            }
            if given == 0.0 {
                // Less than one column per weight: hand them out one by one.
                for &i in &open {
                    if left <= 0.0 {
                        break;
                    }
                    if out[i] < kids[i].max && !(kids[i].step > 1.0) {
                        out[i] += 1.0;
                        left -= 1.0;
                    }
                }
                break;
            }
            left = room - sum(out.iter().copied());
            guard += 1;
        }
        let mut left = room - sum(out.iter().copied());
        let grown = |i: usize, out: &[f64]| {
            let k = &kids[i];
            let top = k.max;
            if top > k.min && top.is_finite() {
                (out[i] - k.min) / (top - k.min)
            } else {
                1.0
            }
        };
        loop {
            let mut best: Option<usize> = None;
            for i in 0..kids.len() {
                if !(kids[i].grow > 0.0) || !stepped(i) {
                    continue;
                }
                if out[i] + kids[i].step > kids[i].max || kids[i].step > left {
                    continue;
                }
                if best.is_none_or(|b| grown(i, &out) < grown(b, &out)) {
                    best = Some(i);
                }
            }
            let Some(b) = best else { break };
            out[b] += kids[b].step;
            left -= kids[b].step;
        }
        return out;
    }
    let min = sum(kids.iter().map(|k| k.min));
    if room <= min {
        return kids.iter().map(|k| k.min).collect();
    }
    let flex: Vec<bool> = kids.iter().map(|k| k.grow > 0.0).collect();
    if flex.iter().any(|f| *f) && flex.iter().any(|f| !*f) {
        let group =
            |want: bool| -> Vec<usize> { (0..kids.len()).filter(|&i| flex[i] == want).collect() };
        let growers = group(true);
        let others = group(false);
        let others_nat = sum(others.iter().map(|&i| kids[i].nat));
        let growers_min = sum(growers.iter().map(|&i| kids[i].min));
        let mut out = vec![0.0; kids.len()];
        let pick = |members: &[usize]| -> Vec<Claim> { members.iter().map(|&i| kids[i]).collect() };
        if room - others_nat >= growers_min {
            for &i in &others {
                out[i] = kids[i].nat;
            }
            for (j, v) in shrink(&pick(&growers), room - others_nat)
                .into_iter()
                .enumerate()
            {
                out[growers[j]] = v;
            }
        } else {
            for &i in &growers {
                out[i] = kids[i].min;
            }
            for (j, v) in shrink(&pick(&others), room - growers_min)
                .into_iter()
                .enumerate()
            {
                out[others[j]] = v;
            }
        }
        return out;
    }
    shrink(kids, room)
}

/// Every child toward its minimum by the same share of its range.
fn shrink(kids: &[Claim], room: f64) -> Vec<f64> {
    let nat = sum(kids.iter().map(|k| k.nat));
    if room >= nat {
        return kids.iter().map(|k| k.nat).collect();
    }
    let min = sum(kids.iter().map(|k| k.min));
    if room <= min {
        return kids.iter().map(|k| k.min).collect();
    }
    let t = (room - min) / (nat - min);
    let mut out: Vec<f64> = kids
        .iter()
        .map(|k| snap(k, k.min + ((k.nat - k.min) * t).floor()))
        .collect();
    // What rounding down left over goes, a step at a time, to the child furthest from its natural
    // size (the earliest of equals), so two stepped children (a meter's gaps) both keep some of
    // theirs rather than the first taking it all.
    let mut left = room - sum(out.iter().copied());
    let step_of = |k: &Claim| if k.step > 1.0 { k.step } else { 1.0 };
    let filled = |i: usize, out: &[f64]| {
        if kids[i].nat > kids[i].min {
            (out[i] - kids[i].min) / (kids[i].nat - kids[i].min)
        } else {
            1.0
        }
    };
    loop {
        let mut best: Option<usize> = None;
        for i in 0..kids.len() {
            let s = step_of(&kids[i]);
            if out[i] + s > kids[i].nat || s > left {
                continue;
            }
            if best.is_none_or(|b| filled(i, &out) < filled(b, &out)) {
                best = Some(i);
            }
        }
        let Some(b) = best else { break };
        out[b] += step_of(&kids[b]);
        left -= step_of(&kids[b]);
    }
    out
}
