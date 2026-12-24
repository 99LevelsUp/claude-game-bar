# Is the headroom good enough for the mugshot's health?

The analysis that the specification asks for (MET-7) before the DOOM skin uses `limits.headroom`.
The last section is a proposal; nothing of it is decided.

## What it computes today

Claude Code tells how many percent of the 5 hour and of the 7 day window are used, never how large
they are. The bar adds up by how much each percentage climbs and takes the ratio of the two sums, `k`:
so many whole 5 hour windows fit into the 7 day one. The headroom is the smaller of

- what is left of the 5 hour window, and
- what is left of the 7 day window, times `k`, which makes it percents of a 5 hour window.

The mugshot shows one of five levels of it: from 80, 60, 40, 20 and below.

## What was wrong in July

`k` came out as 0.33, which is impossible, and the face was bloody with 76 % of the window left. The
analysis of that time named two causes: climbs that are lost when a window is reset, and many sessions
that wrote one file without a lock. Since then the sums are kept for each account, one process writes
at a time, readings that cannot be real are left out, and `k` is at least 1.

## What there is to look at

There is no recording of the percentages over time: the recorded cases hold single moments with made-up
sums, and Claude Code's transcripts do not have the numbers. So this rests on two things:

1. **The sums of two real accounts**, collected by the released 3.x bar with the same formula. They give
   `k` = 7.4 (from 453 points of the 7 day window) and `k` = 6.0 (from 206 points). Both are plausible,
   and neither is near the broken value.
2. **A simulation**: six weeks of work in bursts, whole percents, 20 runs for each row, with the true
   `k` known.

| True `k` | A reading every | Estimate after 6 weeks | The same when a reset counts |
|---:|---|---:|---:|
| 4 | 1 min | 3.96 | 3.96 |
| 4 | 10 min | 3.83 | 3.96 |
| 4 | 60 min | 3.25 | 3.84 |
| 7 | 1 min | 6.98 | 6.98 |
| 7 | 10 min | 6.69 | 6.98 |
| 7 | 60 min | 5.45 | 6.70 |
| 12 | 10 min | 11.38 | 12.02 |

## What follows

- **Lost resets were the smaller cause.** While somebody works, readings come every few seconds to
  minutes, and the estimate is then 1 to 5 % low. The lock and the separate accounts repaired the rest.
- **The weak part is the start.** With one point of the 7 day window seen, `k` is anything from 1 to
  twice the true value, because both percentages are whole numbers. Before that point the 7 day window
  is ignored: with 90 % of it used on the first day the face is healthy.
- **It never forgets.** After a change of the plan the old sums go on counting for months.
- **The 7 day window rarely matters.** With `k` = 7 it is the smaller one only when more than about 86 %
  of it is used.

## Proposal

Keep the formula and repair its three weak parts:

1. After a reset, what the new window shows counts as climbed.
2. The sums start as if 5 points of the 7 day window had been seen with `k` = 6, instead of waiting for
   the first point. What is really measured outweighs that within days.
3. When the 7 day sum reaches 200 points, both sums are halved, so that a new plan is learned in weeks.

How often the health level is another one than with the true `k`, in the first three days of an account
whose 7 day window is already used to some part (60 runs each):

| True `k` | Today | By two levels or more | Proposed | By two levels or more |
|---:|---:|---:|---:|---:|
| 3 | 1.4 % | 0.2 % | 3.7 % | 0.2 % |
| 4.5 | 1.8 % | 0.2 % | 1.2 % | 0.0 % |
| 6 | 1.3 % | 0.3 % | 0.4 % | 0.0 % |
| 7.4 | 1.1 % | 0.2 % | 0.8 % | 0.0 % |
| 12 | 0.5 % | 0.1 % | 2.7 % | 0.5 % |

It is better near the values that were seen and worse far from them; a plan with a very different ratio
is wrong for some days longer. The gain is small in all cases, because the 7 day window rarely decides.

Not proposed: ratios of single steps with a median, as in July. With whole percents a step of the 7 day
window is nearly always 1, so a single ratio says little, and the sums already average them.

**A question for the owner:** the health says how much can still be used, not whether it lasts until
the reset. With 30 % left and five minutes to go the face is bloody, though nothing is wrong. That is
what "health" meant so far, and the proposal keeps it.
