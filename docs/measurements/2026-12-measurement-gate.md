# Measurement gate: native tick against a resident daemon

> **A record, no longer runnable.** 4.0 has no statusLine tick and no shared daemon: each session's
> bar is one process, the Claude Code mod's child. The probe modes and the soak described here were
> removed with the shared daemon; `cargo xtask measure` now measures the per-session processes.

Before the 4.0 tick is built, this gate decides whether a native tick that talks to a resident
daemon over owner-only local IPC is acceptable under Git Bash on Windows and on the Pi, and checks
the platform behaviour the 4.0 design rests on. The tick measured here is the probe tick
(`claude-game-bar probe-tick`): it reads the session payload, hands it to the probe daemon over the
real IPC and prints the fixed frame the daemon answers with. The probe daemon runs the same reaper
the 4.0 daemon will run.

## Thresholds (2026-12-08, written before any measurement)

Fixed before the first soak. A result is read against these lines only; they are not adjusted
after the numbers come in.

**The arms.** The 3.x arm runs the bash client (`src/gamebar-client.sh`) against the 3.x Node
render daemon. The native arm runs the probe tick against the probe daemon. Both run the way Claude
Code runs a statusLine command: through Git Bash on Windows (`bash -c '<command>'`), through
`/bin/sh` on the Pi. The arms run in alternating windows of equal length on the same machine, never
at the same time, with the same number of concurrent sessions (at least three) and the reaper on in
both. Fork errors come from one machine-wide MSYS section, so arms running at the same time could
not be told apart.

**Tick wall time.** The wall time of one tick is measured by the driver from the start of the shell
to the end of its output, per tick, over all sessions of a window. For the native arm:

| platform | native p95 must be at most |
|---|---|
| Windows, Git Bash | the 3.x arm's p95 of the same soak, and 150 ms |
| Pi (Linux, `/bin/sh`) | the 3.x arm's p95 of the same soak, and 100 ms |

The p95 is taken over every tick of the arm's windows together; the per-window p95 is recorded so
a drift over the soak shows.

**Frozen bar.** A session's bar counts as frozen when it shows no live frame for more than 10 s:
no tick of that session printed a frame the daemon answered (native arm) or a frame the daemon
renewed (3.x arm: neither the offline line, nor the greyed copy, nor empty output). The clock of
each session starts at the beginning of its window, so a daemon that never comes up counts.

**Fork error.** A tick whose stderr contains `add_item` with `errno`, or `fork: `: the two forms
the MSYS runtime prints when the shared section is corrupt or a fork fails.

**MSYS process count.** The number of live `bash.exe` and `sh.exe` processes, sampled once a
second during each window (Windows only). It is recorded; it does not decide.

**The pass rule.** The gate passes when, during the soak with the reaper on:

1. the native arm has zero fork errors,
2. the native arm has zero frozen bars, and
3. the native arm's p95 tick wall time is within the line above for its platform.

The result is read as a no-regression check against the 3.x arm of the same soak, not as proof
that Claude Code's Git Bash flood is gone: the flood comes from every shell-form hook, the Bash
tool and the statusLine wrapper together, and the native tick removes only the bar's share. Fork
errors that persist in the native arm with the reaper on go back to the owner. They do not switch
the tick back to bash.

**Probe tick deadline.** The probe tick gives the daemon 300 ms from its own start to answer. A
daemon that accepts but does not answer in time leaves the tick printing its own frame and exiting;
a missing daemon makes the tick print its own frame and start one detached, throttled by a claim
file (one start per 15 s).

## How to run

The soak needs hours on a machine that is in normal use, so the owner starts it. The driver is
`cargo xtask measure`. It runs every tick, daemon and runtime file inside a fresh sandbox under the
temp directory (runtime, user and temp directories all point there), so it never reads or writes the
live bar's files; it stops what it started at the end of each window and on exit.

Build the binary the native arm measures first, from the commit under test:

```
cargo build --release -p gamebar
```

On Windows, run the 3.x arm from a checkout other than the one wired into the live bar: the 3.x
daemon's pipe is one per checkout, so the live daemon of the same checkout makes the soak's daemon
exit (the driver then reports that the 3.x daemon never came up). A worktree of this repository
works. Node must be on `PATH` (or pass `--node`), because the 3.x arm starts `node src/daemon.js`.

**Windows, Git Bash (about 4 hours, 3 sessions, 16 alternating windows of 15 minutes):**

```
cargo xtask measure --sessions 3 --window-secs 900 --windows 16 --out target/measure/windows
```

Git Bash is taken from `C:/Program Files/Git/bin/bash.exe` (the stub Claude Code starts); pass
`--bash <path>` for another one.

**Pi (about 4 hours, 3 sessions, 16 alternating windows of 15 minutes):**

```
ssh <user>@<pi-host>
cd <checkout>
cargo build --release -p gamebar
cargo xtask measure --sessions 3 --window-secs 900 --windows 16 --out target/measure/pi
```

On the Pi the shell is `/bin/sh`, as Claude Code uses there, and the 3.x arm hands the tick to the
first bash 5 found, as the 3.x installer does. The MSYS count is recorded as absent.

**What the driver writes** into the `--out` directory: `results.json` (every window, both arms'
totals and the checks of the pass rule above), `results.md` (the same as tables) and `ticks.csv`
(one row per tick); they are rewritten after every window, so an interrupted soak keeps what it
measured. A window in which no tick showed a live frame stops the soak: that arm is not working
(for example a daemon that never came up), and its timings would mean nothing. Paste `results.md` into the Results section below with the date, the machine
(without its name) and the commit measured.

If the driver is interrupted (Ctrl+C, a closed terminal), it cannot stop what the current window
started: end any leftover `node src/daemon.js` or `claude-game-bar probe-daemon` process whose
working directory is a `gamebar-measure-*` folder in the temp directory, then delete those folders.

**Options worth knowing:** `--arms 3x,native` (the default; one arm alone is not a gate run),
`--interval-ms 1000` (the statusLine refresh), `--frozen-secs 10`, `--tick-timeout-secs 30`
(a tick still running then is killed and counted as a timeout), `--exe <path>` (the binary for the
native arm, default `target/release/claude-game-bar`), `--repo <path>` (the 3.x checkout, default
this repository). `--reap off` exists only for a short smoke run on a machine where the reaper
must not touch other sessions' shells; such a run is marked as not a gate run.

## Platform checks the owner runs

Each item is recorded in the Results section with the date and what was seen. Behaviour the
platform blocks is designed around, never bypassed.

- [ ] **A detached daemon outlives the tick's process tree and does not hold its output.** In a
  scratch project, point the statusLine at the probe tick (`"command": "<path>/claude-game-bar.exe
  probe-tick"`), start Claude Code, check that a `claude-game-bar.exe probe-daemon` process runs,
  then close the Claude Code window. The daemon is still running afterwards, and while the session
  ran the bar refreshed every second (a tick whose output was held open would never finish and the
  bar would stop). Stop the daemon afterwards from Task Manager (or `kill <pid>` on the Pi).
- [x] **A spawn loop every 10 ms during a settings switch never fails.** Copy the release binary
  into two version folders under the user directory, write the first one's path into a text file,
  then run

  ```
  cargo xtask spawn-loop --exe-from <file> --every-ms 10 --secs 120
  ```

  and, while it runs, replace the file's content with the second folder's path (write a new file
  and rename it over the old one, as a settings switch does). The loop starts the path named in the
  file every 10 ms with `--version` and reports every start that failed or printed something
  else; the check passes with zero failures.
- [x] **The binary runs from a user-directory version folder under Defender, and under Smart App
  Control where it is available.** Copy the release binary into a version-named folder under the
  user directory (for example `%LOCALAPPDATA%\claude-game-bar\installs\<id>\bin\<version>-<hash>\`),
  run it there with `--version`, with `probe-tick` (stdin from a file) and let that tick start the
  probe daemon. Record any Defender or Smart App Control prompt, block or delay. Note whether Smart
  App Control is on, off or not available on the machine.
- [ ] **How a running Claude Code session reacts to a changed hook command.** With a session
  running, change one hook's command in the settings file to a different path. Record which of
  these happens: the session re-reads it silently, re-reads it with a review prompt, or keeps the
  old command until restart.
- [ ] **How a running Claude Code session reacts to a changed statusLine command.** The same for
  the statusLine command: re-read silently, re-read with a review prompt, or keep the old one.

## Results

### Windows soak, 11.12.2026

Commit 67aa38f, release build, on a Windows 11 Enterprise x86_64 desktop that was in ordinary use
during the soak; Git Bash `C:/Program Files/Git/bin/bash.exe`; 11:43 to 15:45.

Platform `windows-x86_64`, 3 sessions, windows of 900 s, interval 1000 ms, frozen after 10 s, reaper on.

| arm | windows | ticks | live | p50 ms | p95 ms | max ms | fork errors | frozen bars | MSYS max |
|---|---|---|---|---|---|---|---|---|---|
| 3x | 8 | 21515 | 21018 | 66.5 | 151.0 | 6281.4 | 0 | 14 | 31 |
| native | 8 | 21596 | 21477 | 79.4 | 150.1 | 1164.1 | 0 | 0 | 44 |

Verdict: **fail**

- `native_fork_errors_zero`: true
- `native_frozen_bars_zero`: true
- `native_p95_at_most_3x_p95`: true
- `native_p95_at_most_limit`: false
- `p95_limit_ms`: 150.0

| window | arm | ticks | live | p95 ms | max ms | fork errors | frozen bars | longest gap s | MSYS median / max |
|---|---|---|---|---|---|---|---|---|---|
| 0 | 3x | 2700 | 2680 | 166.9 | 568.1 | 0 | 0 | 5.7 | 6 / 31 |
| 1 | native | 2700 | 2697 | 144.8 | 625.2 | 0 | 0 | 1.3 | 7 / 22 |
| 2 | 3x | 2700 | 2697 | 107.1 | 258.5 | 0 | 0 | 1.2 | 7 / 21 |
| 3 | native | 2696 | 2598 | 519.0 | 1164.1 | 0 | 0 | 8.8 | 8 / 44 |
| 4 | 3x | 2700 | 2697 | 103.7 | 518.2 | 0 | 0 | 1.4 | 7 / 21 |
| 5 | native | 2700 | 2697 | 155.1 | 730.6 | 0 | 0 | 1.7 | 6 / 26 |
| 6 | 3x | 2700 | 2697 | 86.6 | 321.3 | 0 | 0 | 1.3 | 5 / 19 |
| 7 | native | 2700 | 2697 | 99.6 | 307.3 | 0 | 0 | 1.2 | 5 / 11 |
| 8 | 3x | 2700 | 2697 | 83.2 | 259.5 | 0 | 0 | 1.2 | 5 / 14 |
| 9 | native | 2700 | 2697 | 102.7 | 292.5 | 0 | 0 | 1.2 | 5 / 14 |
| 10 | 3x | 2700 | 2697 | 101.6 | 232.0 | 0 | 0 | 1.1 | 5 / 19 |
| 11 | native | 2700 | 2697 | 105.2 | 293.8 | 0 | 0 | 1.2 | 5 / 18 |
| 12 | 3x | 2700 | 2697 | 92.0 | 274.9 | 0 | 0 | 1.2 | 5 / 15 |
| 13 | native | 2700 | 2697 | 149.7 | 387.2 | 0 | 0 | 1.2 | 5 / 19 |
| 14 | 3x | 2615 | 2156 | 1086.6 | 6281.4 | 0 | 14 | 42.9 | 6 / 24 |
| 15 | native | 2700 | 2697 | 113.9 | 309.1 | 0 | 0 | 1.2 | 5 / 15 |

**Reading.** The Windows run fails the rule, and not by chance. Over all windows the native p95 is
over the 150 ms line, and it is under the 3.x p95 only because one 3.x window (14) was a burst of
machine load. Without the two burst windows the native arm passes the 150 ms line and fails the
comparison with 3.x. Either way the result is a fail, and a rerun on a quieter machine would most
likely fail the comparison. The lines are not moved after the fact. What the numbers show beside
the verdict, recorded for the owner's decision:

- Each arm had one window with a burst of machine load. Window 3 (native) had about seven minutes
  of ticks up to 1.2 s and 98 ticks that printed the tick's own frame; no bar froze. Window 14 (3x)
  had about nine minutes of ticks up to 6.3 s, 456 grey frames and 14 frozen bars.
- Without those two windows the native arm's p95 is 121.7 ms against 104.3 ms for 3.x, and its p50
  78.3 ms against 65.8 ms. Outside the bursts the native tick is about 13 ms slower in the middle
  of the distribution.
- A diagnostic run after the soak (100 Git Bash `-c` starts each, same machine, averages):
  an empty command 74.0 ms, `cat /dev/null` 92.3 ms, `claude-game-bar.exe --version` 102.1 ms,
  `cmd.exe /c rem` 106.9 ms. The loop ran from a Git Bash parent, so these averages are not
  comparable with the soak's p50s, only with each other. Most of a tick is Git Bash's own start,
  which no arm avoids. An MSYS program started from it adds about 18 ms and a Windows program 28
  to 33 ms. The 3.x client is sourced into the statusLine's bash and its live-frame path uses only
  bash builtins (`read`, `printf`, redirections), so the native arm pays one Windows process start
  that 3.x does not. That start is structural to running a separate binary from the statusLine
  command, not a cost of the native tick's own work.

### Owner's decision, 15.12.2026

The owner accepted the Windows result and amended the Windows line to "native p95 at most 150 ms",
without the comparison with the 3.x arm (#155, option 1). The soak's own lines above stay as they
were written; this is a decision taken on the failed result, not a rereading of it. Over all
windows the native p95 of 150.1 ms is still 0.1 ms over the amended line, carried by the load burst
of window 3; without the two burst windows it is 121.7 ms. The owner accepted the run as it is,
without a rerun. The native tick
costs about 13 ms at p50 and 17 ms at p95 more than 3.x on a quiet machine, the price of one
Windows process start from Git Bash. In return no bar froze under load, Node is gone and the tick
is native. The tick moves to the native binary on Windows as well, and drawing the bar outside the
statusLine command (#154) stays the long-term direction for removing Git Bash from the tick.

### Pi soak, 11.12.2026

Commit 67aa38f, release build, on a Raspberry Pi 5 (aarch64 Linux), ticks through `/bin/sh`;
about 11:50 to 15:55. Built with Rust 1.100.0, the toolchain installed there, instead of the
pinned 1.99.1 (the crates' `rust-version` is met).

Platform `linux-aarch64`, 3 sessions, windows of 900 s, interval 1000 ms, frozen after 10 s, reaper on.

| arm | windows | ticks | live | p50 ms | p95 ms | max ms | fork errors | frozen bars | MSYS max |
|---|---|---|---|---|---|---|---|---|---|
| 3x | 8 | 21600 | 21576 | 5.8 | 7.2 | 14.7 | 0 | 0 | null |
| native | 8 | 21600 | 21576 | 1.9 | 3.0 | 7.6 | 0 | 0 | null |

Verdict: **pass**

- `native_fork_errors_zero`: true
- `native_frozen_bars_zero`: true
- `native_p95_at_most_3x_p95`: true
- `native_p95_at_most_limit`: true
- `p95_limit_ms`: 100.0

| window | arm | ticks | live | p95 ms | max ms | fork errors | frozen bars | longest gap s | MSYS median / max |
|---|---|---|---|---|---|---|---|---|---|
| 0 | 3x | 2700 | 2697 | 7.4 | 11.7 | 0 | 0 | 1.0 | n/a |
| 1 | native | 2700 | 2697 | 3.0 | 5.2 | 0 | 0 | 1.0 | n/a |
| 2 | 3x | 2700 | 2697 | 7.1 | 14.7 | 0 | 0 | 1.0 | n/a |
| 3 | native | 2700 | 2697 | 3.0 | 7.6 | 0 | 0 | 1.0 | n/a |
| 4 | 3x | 2700 | 2697 | 7.3 | 9.9 | 0 | 0 | 1.0 | n/a |
| 5 | native | 2700 | 2697 | 3.1 | 5.3 | 0 | 0 | 1.0 | n/a |
| 6 | 3x | 2700 | 2697 | 6.8 | 9.9 | 0 | 0 | 1.0 | n/a |
| 7 | native | 2700 | 2697 | 3.0 | 3.9 | 0 | 0 | 1.0 | n/a |
| 8 | 3x | 2700 | 2697 | 6.6 | 9.9 | 0 | 0 | 1.0 | n/a |
| 9 | native | 2700 | 2697 | 3.0 | 3.7 | 0 | 0 | 1.0 | n/a |
| 10 | 3x | 2700 | 2697 | 7.1 | 13.3 | 0 | 0 | 1.0 | n/a |
| 11 | native | 2700 | 2697 | 3.0 | 3.9 | 0 | 0 | 1.0 | n/a |
| 12 | 3x | 2700 | 2697 | 7.2 | 11.1 | 0 | 0 | 1.0 | n/a |
| 13 | native | 2700 | 2697 | 3.0 | 4.0 | 0 | 0 | 1.0 | n/a |
| 14 | 3x | 2700 | 2697 | 7.3 | 11.5 | 0 | 0 | 1.0 | n/a |
| 15 | native | 2700 | 2697 | 3.1 | 4.4 | 0 | 0 | 1.0 | n/a |

The native tick is two to three times faster than 3.x (p50 1.9 against 5.8 ms, p95 3.0 against 7.2 ms), with no errors and no
frozen bars; the gap the Windows run shows does not appear here.

### Platform checks, 11.12.2026

- **Spawn loop:** 12,000 starts in 120 s, every 10 ms, with two settings switches during the run;
  0 failed, the slowest start 51 ms. Passes.
- **Defender and Smart App Control:** the binary ran from
  `%LOCALAPPDATA%\claude-game-bar\installs\<id>\bin\<version>-<hash>\`. `--version` took 73 ms;
  `probe-tick` three times exited 0 in 77 to 91 ms and started the probe daemon. No Defender prompt,
  block or delay was seen. Smart App Control is off on this machine.
- **Detached daemon, changed hook command, changed statusLine command:** pending; these need the
  owner at a Claude Code window.
