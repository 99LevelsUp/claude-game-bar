# What the DOOM skin costs

Measured in December 2026 with `cargo xtask measure --skin doom`, a release build, 3 sessions for 60 s,
with 2 events a second in each, 5 rows high.

| Host and skin | CPU, % of one core | Private memory, peak | A frame without a build, mean |
|---|---:|---:|---:|
| Windows x64, `doom`, 120 columns | 2.1 to 2.9 | 6.6 MiB | 0.5 ms |
| Windows x64, `doom`, 200 columns | 2.4 to 2.7 | 7.1 MiB | 0.6 ms |
| Windows x64, `test`, 120 columns, the same hour | 2.4 to 2.9 | 6.6 MiB | not noted |
| Windows x64, `minimal`, 120 columns, the same hour | 0.8 to 1.0 | 4.8 MiB | not noted |
| Raspberry Pi 5, `doom`, 120 columns | 0.5 to 0.6 | 2.9 MiB | 0.4 ms |
| Raspberry Pi 5, `doom`, 200 columns | 0.7 | 3.2 MiB | 0.5 ms |
| Raspberry Pi 5, `test`, 120 columns, the same hour | 0.5 | 3.3 MiB | 0.5 ms |

- No frame was ready more than 100 ms after its time.
- The skin costs about as much as `test`. On this day `test` took 2.4 to 2.9 % on the Windows host
  instead of the 1.0 to 1.8 % of earlier runs ([m2-images.md](m2-images.md)), so numbers of different
  days are not to be compared there.
- The first frame takes up to 50 ms on Windows, for the sizes of all 42 pictures are read then; on the
  Raspberry Pi it is 8 to 12 ms. The next times the surface is built take 1 to 4 ms.
- The proposed limits, 5 % and 8 MiB on Windows and 3 % and 4 MiB on the Raspberry Pi, hold.
