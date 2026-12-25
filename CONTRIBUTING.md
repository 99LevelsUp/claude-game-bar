# Contributing to claude-game-bar

The repository is [99LevelsUp/claude-game-bar](https://github.com/99LevelsUp/claude-game-bar), and
the binary is `claude-game-bar`. Settings from the environment are named `GAMEBAR_*`.

[docs/architecture.md](docs/architecture.md) explains how the bar is built: the mod, the session
process, the render core and the skins. Read it first; this file covers how to change things.
[docs/skins.md](docs/skins.md) is for whoever writes a skin.

## Ideas and bugs

Open proposals, ideas and bugs are [GitHub Issues](https://github.com/99LevelsUp/claude-game-bar/issues).
Labels give the area, `bug` or `enhancement`, and the state when it is not plain open work: `idea`
(not decided yet), `blocked` (waiting on something outside the project) or `needs-decision`
(waiting on the maintainer). A pull request that finishes an issue says `Fixes #<number>` in its
description, which closes the issue when it merges.

The plans and ideation documents in `docs/` cite the IDs of the backlog that came before the issues
(D-18, G-5, …); `docs/BACKLOG.md` maps each one to its issue.

## Changes go through a pull request

`master` is protected: it cannot be force-pushed or deleted, and it takes changes only through a
pull request whose required checks have passed. The required checks are the `Rust` workflow's
`lint` job, its three `test (…)` jobs (Windows x64, Linux x64 and Linux arm64) and its `mod (…)`
jobs. No review
approval is required. This holds for everyone, including the repository owner.

1. Branch from an up-to-date `master`: `git switch master && git pull && git switch -c <type>/<topic>`
   (`feat/`, `fix/`, `docs/`, `chore/`, `release/`).
2. Commit as often as you like and push the branch: `git push -u origin <branch>`.
3. Open a pull request: `gh pr create --fill` (or `--draft` while it is in progress; the checks
   run on every push either way).
4. When the checks are green, merge with a merge commit: `gh pr merge --merge --delete-branch`.
   Merge commits keep the branch's commit hashes, which commit messages and PR descriptions
   refer to.
5. Update your local `master`: `git switch master && git pull`.

## Building and testing

`rust-toolchain.toml` pins the Rust version with `rustfmt` and `clippy`; rustup installs it on the
first `cargo` command. Run what CI runs before you push:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

The `Rust` workflow (`.github/workflows/rust.yml`) runs `fmt` and `clippy` once (`lint`), and the
tests on `x86_64-pc-windows-msvc`, `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl`,
each building the release binary and uploading it as a workflow artifact.

The mod has tests of its own, run by Claude Code itself (see [mod/README.md](mod/README.md)). They
need no account; the `mod (…)` jobs run them on the oldest Claude Code that the mod says it runs on and
on a recent one:

```bash
claude plugin validate mod
claude plugin test mod
```

`cargo xtask measure` starts a number of `claude-game-bar bar` processes fed by a fake mod and
reports what they cost in CPU and memory, how long their frames took and how many were late. With
`--skin <name or folder>` they draw that skin.

## The skins of this repository

`skins/minimal/` is compiled into the binary. `skins/test/` uses every element, every property and
every metric, and a test fails when it misses one: whoever adds an element, a property or a metric
adds it there too. `skins/doom/` is DOOM's status bar; its pictures are from DOOM (1993), id Software,
and not under the license of this repository. `skins/minecraft/` has no picture.

`golden/` holds what they show at some sizes, drawn from fixed metrics:

- `<skin>/<size>.rects` says where each element is and what there was no room for. The rules of the
  layout are a part of the contract with every skin, so `cargo test` compares these files exactly.
  They change only together with the skins themselves: `cargo xtask golden rects`.
- `<skin>/<size>.cells` has the lines with their characters and colours, which a better drawing may
  change. No test compares them. `cargo xtask golden check` says what is another one now,
  `cargo xtask golden show` prints the frames, and once the maintainer accepts them
  `cargo xtask golden accept` writes them.

`cargo xtask sweep <the folder of a skin>` draws any skin at every size from 58×1 to 200×5 and says
where it fails, what is dropped and what is cut. It judges nothing.

A skin is published by a merge that raises the version in its `manifest.toml`: the `Skins` workflow
(`.github/workflows/skins.yml`) packs it into the release `skins` and adds it to the index there. A
version that is published never changes, so a change without a new version reaches nobody.

## The corpus

`corpus/` holds sessions recorded from the bar before 4.0: what each render read from outside (the
settings, the clock, the payload, the state files before and after) and the values of the metrics. `cargo
test` replays them against the metrics (`crates/gamebar-core/tests/metrics_corpus.rs`), and
`corpus/widths.json` holds the width of every character in them. It is frozen data: no recorded file is
edited to make a case pass. Corpus files are binary in git.

## Releases

Only the owner releases; [RELEASING.md](RELEASING.md) says how.
