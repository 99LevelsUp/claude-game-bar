# What the Minecraft skin costs

Measured in December 2026 with `cargo xtask measure --skin minecraft`, a release build, 3 sessions for
60 s, with 2 events a second in each, 5 rows high.

| Host and skin | CPU, % of one core | Private memory, peak | A frame without a build, mean |
|---|---:|---:|---:|
| Windows x64, `minecraft`, 120 columns | 1.5 to 2.0 | 6.4 MiB | 0.3 ms |
| Windows x64, `minecraft`, 200 columns | 0.8 to 1.0 | 6.4 MiB | 0.4 ms |
| Windows x64, `test`, 120 columns, the same hour | 1.4 | 6.5 MiB | 0.5 ms |
| Raspberry Pi 5, `minecraft`, 120 columns | 0.4 | 2.7 MiB | 0.3 ms |
| Raspberry Pi 5, `minecraft`, 200 columns | 0.4 | 2.8 MiB | 0.3 ms |
| Raspberry Pi 5, `test`, 120 columns, the same hour | 0.5 to 0.6 | 2.9 MiB | 0.5 ms |

- No frame was ready more than 100 ms after its time.
- On Windows the runs of one hour differ by a factor of two, more than the skins do: 200 columns can not
  really cost half of 120. The Raspberry Pi is steady, and there the skin costs a little less than `test`.
- The proposed limits, 5 % and 8 MiB on Windows and 3 % and 4 MiB on the Raspberry Pi, hold.
