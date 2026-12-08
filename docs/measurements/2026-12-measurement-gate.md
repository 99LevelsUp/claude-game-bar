# Measurement gate: native tick against a resident daemon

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
- [ ] **A spawn loop every 10 ms during a settings switch never fails.** Copy the release binary
  into two version folders under the user directory, write the first one's path into a text file,
  then run

  ```
  cargo xtask spawn-loop --exe-from <file> --every-ms 10 --secs 120
  ```

  and, while it runs, replace the file's content with the second folder's path (write a new file
  and rename it over the old one, as a settings switch does). The loop starts the path named in the
  file every 10 ms with `--version` and reports every start that failed or printed something
  else; the check passes with zero failures.
- [ ] **The binary runs from a user-directory version folder under Defender, and under Smart App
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

Pending: no soak has been run yet.
