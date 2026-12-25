# Is the headroom good enough for the mugshot's health?

The analysis that the specification asks for (MET-7) before the DOOM skin uses `limits.headroom`.
The owner decided on 25.12.2026 that the metric shall match reality as well as it can; the last
section says what was built for it.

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
2. **A simulation**: work in bursts, whole percents, windows that start with the first use, with the
   true `k` known. A part of the use may come from another device, unseen until the next reading.

The estimate after six weeks (20 runs for each row), true `k` = 7:

| A reading every | Use elsewhere | Today | A reset counts as climbed | A step over a reset is left out |
|---:|---:|---:|---:|---:|
| 1 min | 0 % | 6.96 | 7.00 | 7.01 |
| 10 min | 0 % | 6.66 | 6.77 | 7.00 |
| 60 min | 0 % | 5.14 | 5.57 | 7.01 |
| 1 min | 50 % | 4.40 | 4.61 | 6.99 |
| 10 min | 50 % | 4.18 | 4.44 | 7.00 |

A first simulation of 24.12. showed a smaller error of today's way and a nearly right value when a
reset counts, also without use from elsewhere. Its code was not kept, so the difference is not explained; this
one replaces it.

## What follows

- **Lost resets matter as soon as readings are rare or another device takes part.** The estimate is
  then up to 40 % low. Counting the new window's use does not repair it, because what the old window
  climbed after its last reading is lost as well.
- **Both climbs must come from the same use.** When a step over a reset is left out for both windows,
  the estimate is right in every row.
- **The start is weak.** Before one point of the 7 day window is seen, it is ignored: with 90 % of it
  used on the first day the face is healthy.
- **It never forgets.** After a change of the plan the old sums go on counting for months.

## What was built

1. A step goes from one pair of readings to the next, each told by one session at once, and counts only
   when neither window was reset or full.
2. The sums start as 1 point of the 7 day window with `k` = 6. That value is a guess near the two real
   accounts, whose sums were learned in the way that reads low.
3. Both sums are halved when the 7 day sum reaches 50 points.

How often the health level is another one than the true one, in percent of the readings (a reading
every 5 min, half of the use elsewhere). The last column uses the true `k`; what is left there comes
from the whole percents, not from the estimate.

| True `k` | When | Today | Built | True `k` known |
|---:|---|---:|---:|---:|
| 3 | first 3 days | 17.5 | 6.5 | 2.3 |
| 3 | days 7 to 42 | 17.5 | 2.3 | 1.9 |
| 6 | first 3 days | 15.2 | 3.3 | 2.6 |
| 6 | days 7 to 42 | 12.5 | 2.4 | 2.2 |
| 7.4 | first 3 days | 10.5 | 3.0 | 2.4 |
| 7.4 | days 7 to 42 | 14.6 | 2.5 | 2.4 |
| 12 | first 3 days | 6.3 | 3.9 | 2.4 |
| 12 | days 7 to 42 | 8.2 | 2.1 | 2.0 |

In the 30 days after a change of the plan from `k` = 6 to 3 (20 % of the use elsewhere) it is 13.4
today and 3.7 as built.

Not built: a reset that counts as climbed with a start of 5 points and halving at 200, the proposal of
24.12. It was clearly worse than this in nearly every row (`k` = 6, days 7 to 42: 11.6). Neither were
ratios of single steps with a median: with whole percents a step of the 7 day window is nearly always
1, so a single ratio says little, and the sums already average them.

## Known limits

A reset by hand that only a session without the other window reports, or none at all, is not noticed
when the use passes the old percentage before the next pair. The ratio is then somewhat low until the
sums fade.

## Open

- **A window whose reset time has passed** still counts with its last percentage until Claude Code
  brings a new reading, in the headroom as in `limits.per5h` and `limits.per7d`.
- **Time to the reset.** The health says how much can still be used, not whether it lasts until the
  reset. With 30 % left and five minutes to go the face is bloody, though nothing is wrong.
