# What the Minecraft skin costs

Measured in December 2026 with `cargo xtask measure --skin minecraft`, a release build, 3 sessions for
60 s, with 2 events a second in each, 5 rows high.

| Host and skin | CPU, % of one core | Private memory, peak | A frame without a build, mean |
|---|---:|---:|---:|
| Windows x64, `minecraft`, 120 columns | 1.6 to 1.9 | 6.4 MiB | 0.3 ms |
| Windows x64, `minecraft`, 200 columns | 0.7 to 1.2 | 6.6 MiB | 0.4 ms |
| Windows x64, `test`, 120 columns, the same hour | 0.9 to 1.5 | 6.6 MiB | 0.5 ms |
| Raspberry Pi 5, `minecraft`, 120 columns | 0.4 | 2.8 MiB | 0.3 ms |
| Raspberry Pi 5, `minecraft`, 200 columns | 0.5 | 2.8 MiB | 0.4 ms |
| Raspberry Pi 5, `test`, 120 columns, the same hour | 0.5 | 3.3 MiB | 0.5 ms |

- On Windows it was measured again after the loop of the chat was rebuilt, with the same result; on the
  Raspberry Pi only before that.
- No frame was ready more than 100 ms after its time.
- On Windows 120 columns cost more than 200 in every run, whichever was measured first, although a frame
  takes no longer. Why is not known. On the Raspberry Pi there is no such difference.
- The proposed limits, 5 % and 8 MiB on Windows and 3 % and 4 MiB on the Raspberry Pi, hold.
