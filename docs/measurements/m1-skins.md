# What a bar costs with the skins of 4.0

Measured in December 2026 with `cargo xtask measure --skin test`. The skin `test` uses every element,
every property and every metric, moves all the time and keeps variables, so a skin that people use
should cost less. Each session is fed a session's events; the numbers are of a release build.

## Each session's process

| Host and load | CPU, % of one core | Private memory, mean | Private memory, peak | Limit proposed before, CPU / memory |
|---|---:|---:|---:|---:|
| Windows x64, 3 sessions, 60 s, Git Bash count on | 1.0 to 1.2 | 6.1 MiB | 6.4 MiB | 8 / 8 MiB |
| Windows x64, 6 sessions, 60 s, Git Bash count on | 1.3 to 1.6 | 6.3 MiB | 6.7 MiB | 7 / 8 MiB |
| Windows x64, 3 sessions, 20 s, Git Bash count on | 2.2 to 2.4 | 6.0 MiB | 6.3 MiB | 8 / 8 MiB |
| Raspberry Pi 5, 3 sessions, 60 s | 0.4 to 0.5 | 3.2 MiB | 3.2 MiB | 3 / 3 MiB |
| Raspberry Pi 5, 6 sessions, 10 events/s, 60 s | 1.4 | 2.9 MiB | 3.0 MiB | 5 / 3 MiB |
| Raspberry Pi 5, 3 sessions, 30 s, the skin `minimal` | 0.2 to 0.3 | 1.9 MiB | 1.9 MiB | 3 / 3 MiB |

The mean is that of the largest session. The run of 20 s has a larger share of the start in it.

The processor time is far below the limits that were proposed. On the Raspberry Pi one session of the
skin `test` went over the 3 MiB of memory proposed, by 0.2 MiB. The proposal from these numbers is 5 %
and 8 MiB on Windows, and 3 % and 4 MiB on the Raspberry Pi. It is not decided.

## A whole frame

Scripts, layout, cells and text of one session, in milliseconds.

| Host and load | No surface built, mean / most | A surface built, mean / most | Frames ready over 100 ms late |
|---|---:|---:|---:|
| Windows x64, 3 sessions | 0.49 / 1.56 | 3.77 / 8.65 | 0 of 367 |
| Windows x64, 6 sessions | 0.48 / 1.39 | 3.79 / 8.66 | 0 of 431 |
| Raspberry Pi 5, 3 sessions | 0.44 / 1.22 | 4.23 / 7.58 | 0 of 310 |
| Raspberry Pi 5, 6 sessions, 10 events/s | 0.66 / 1.70 | 5.10 / 9.18 | 0 of 592 |

A surface was built three or four times in a minute. All other frames took new values, scrolled, or
went on with a coroutine, and cost about a tenth.

## What was not the same

The binary on the Raspberry Pi was built with Rust 1.100.0, which was there, and not with the version
that `rust-toolchain.toml` names. The measurements feed the bar through its pipe; what Claude Code
itself needs to draw a frame is not in them.
