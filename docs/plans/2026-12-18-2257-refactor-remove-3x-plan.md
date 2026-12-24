---
title: Remove claude-game-bar 3.x - Plan
type: refactor
date: 2026-12-18
topic: remove-3x
artifact_contract: ce-unified-plan/v1
product_contract_source: ce-plan-bootstrap
execution: code
---

# Remove claude-game-bar 3.x - Plan

> **Revised 19.12.2026 (owner):** the work moves to spec-driven development: the 4.0 requirements are written first and 4.0 is built from them, and the 3.x transition is not handled. This plan is cut to a plain removal: U1, U2, U3, U5, U6 and U7 stay; U4 and the cleanup at the user (R4, R5, R10 and their Key Decisions and KTDs) are dropped, and `crates/gamebar/src/retire.rs` stays as it is until the spec decides about it. Statements below about the bar cleaning 3.x wiring no longer apply.

## Goal Capsule

- **Objective:** The repository holds only the 4.0 bar, so every change, test run and document is about the bar users will run from now on. A user who still has 3.x wired into Claude Code's settings loses that wiring the first time a 4.0 bar starts, and never ends up with hooks that point at files that are gone.
- **Means:** Delete every 3.x file and workflow, move what 4.0 still reads out of the 3.x folders, and let the 4.0 bar run the existing 3.x retirement rule at its start (KTD4).
- **Product authority:** The owner. Decisions dated 18.12.2026: version 3 goes away without a trace ("the king is dead, long live the king").
- **Open blockers:** None.
- **Execution profile:** one pull request.
- **Stop conditions:** stop and report to the owner when a test that guards 4.0 behaviour can only pass by deleting it; when the corpus replay shows a difference other than the rewritten path (KTD2); or when evidence shows a session-settled decision cannot work.
- **Who finishes:** the implementing agent builds, tests and opens the pull request, and switches the ruleset's required checks at merge time (KTD6); the owner reviews and merges ("mergni").

---

## Product Contract

### Summary

All 3.x code leaves the repository: the Node.js and bash bar under `src/`, `bin/cli.js`, the JavaScript tests and scripts, `tools/fix-msys.cmd`, the root npm package and the 3.x workflows. Nothing is kept for a transition: no hook forwarder, no statusLine forwarder, no shadow run. The game data that 4.0 reads moves from `src/games/` to `games/`. The 4.0 bar removes a user's 3.x statusLine and hooks from their settings on its own, with the rule `retire.rs` already implements. The documentation describes only 4.0.

### Problem Frame

The repository carries two bars. 3.x is the released Node.js and bash statusLine bar; 4.0 is the Rust bar started by the Claude Code mod, one process per session, finished through PRs #179, #180 and #182. Every change still pays for 3.x: CI runs its npm tests, the docs describe it as the product, and the 4.0 code is full of pointers into its files. The earlier plans kept 3.x alive through the cutover with forwarders and a shadow run (`docs/plans/2026-12-07-1751-refactor-rust-rewrite-plan.md` U18; the per-session plan's R24, R29 and U10 steps 3-4, on branch `docs/ideation-per-session-luau`). The owner dropped that transition on 18.12.2026.

Users who installed 3.x have its statusLine and up to 11 hook commands in their Claude Code settings, pointing into the installed `claude-game-bar` npm package. If those scripts vanish while the settings still name them, every hook call fails, and a failing hook without a matcher has blocked all tools on this machine before. The removal must therefore come with a cleanup that runs where the user is: in the 4.0 bar.

### Key Decisions

- **3.x leaves without a trace.** Governs R1-R3. (session-settled: user-directed — chosen over no-op hook forwarders for one release and a statusLine forwarder that asks for `install`: the owner wants 3.x gone, not phased out.)
- **The 4.0 bar cleans up the 3.x wiring at its start; later the 4.0 npm package's postinstall does too.** Governs R4, R5. (session-settled: user-approved — chosen over cleaning only at bar start and over no cleanup at all: a user who updates the npm package without the plugin must not end up with broken hooks.)
- **Order of the remaining 4.0 work: this removal, then the Luau layouts (area A, #174, #175, #177), then install, distribution and the 4.0 release.** (session-settled: user-approved — chosen over install before Luau, which would ship a skin format that breaks right after, and over Luau first, which would keep the JavaScript and its CI alive longer.)
- **The corpus's recorded games path is rewritten, once.** Governs R7. (session-settled: user-approved — chosen over a path alias in the replay, which keeps a 3.x path in the code, and over keeping `src/games`.)
- **The required checks move to the Rust jobs by a ruleset change.** Governs R9. (session-settled: user-approved — chosen over naming new jobs `test` and `e2e` to satisfy the old rule, and over leaving the switch to the owner.)
- **No 3.x maintenance branch.** The 3.x tags and the published npm versions stay as history; no further 3.x release is made.
- **An entry in 3.x's exact form whose script no longer exists is removed, and a manual `retire-3x` command stays.** Governs R4, R10. (session-settled: user-approved 19.12.2026 — chosen over a manual command alone and over handling clones by hand: a 3.x run from a git clone loses its scripts and `package.json` on the first pull of `master`, so ownership can no longer be proven, and a hook whose script is gone can only fail.)
- **Backups of project and local settings go to the game-bar user folder.** Governs R4. (session-settled: user-approved 19.12.2026 — chosen over all backups there and over a sibling `.3x.bak`: a sibling of `settings.local.json` is not covered by the usual ignore rule and could be committed with private values.)
- **The three JavaScript files of the asset packages stay until area A.** Governs R1. (session-settled: user-approved 19.12.2026 — chosen over resolving scripts by their `.toml` now: the skins name the `.js`, script resolution checks that it exists, so deleting it stops the mugshot, the hotbar highlight and the chat library.)
- **The plugin gate stays; only the Claude Code version gate goes in the bar.** Governs R4. (Restores the owner's B3 decision of 18.12.2026 that a plugin enabled in any settings file is enough; a session started with `--plugin-dir` alone does not retire 3.x.)

### Requirements

**Removal**

- R1. The repository holds no 3.x code: no JavaScript or shell bar (`src/`), no `bin/cli.js`, no JavaScript tests, snapshots or helpers under `test/`, no `scripts/*.mjs`, no `tools/fix-msys.cmd`, no root `package.json` or `package-lock.json`. The TypeScript mod (`mod/`) and the asset packages (`packages/<game>/`, with their `package.json`) are 4.0 and stay; the three JavaScript files inside them stay until area A replaces the scripts (Key Decisions).
- R2. No 3.x workflow remains: `test.yml`, `publish.yml` and `oneshot-cost.yml` are gone, and the remaining workflows say nothing about 3.x.
- R3. Nothing written in the repository describes 3.x as current or points at a deleted file: code comments in `crates/` and `mod/`, `CLAUDE.md`, `README.md`, `CONTRIBUTING.md`, `RELEASING.md`, `docs/architecture.md`, `docs/4.0-drop-ledger.md`, `packages/README.md`, `mod/README.md`, `Cargo.toml`, `.gitattributes` and the workflow headers. `CHANGELOG.md`, `docs/BACKLOG.md`, `docs/ideation/` and `docs/plans/` are history and stay. `retire.rs` and its tests are the one place that knows what 3.x wrote.

**Cleanup at the user**

- R4. A 4.0 bar, once per start, after its first frame has been written and its forwarded environment applied, removes the 3.x statusLine and hook entries from the user, project and local settings files of its session, by the ownership, link and lock rules `retire.rs` implements today, with these changes:
  - the plugin gate applies; the Claude Code version gate does not (a running bar proves it);
  - the config folder is the session's (the `CLAUDE_CONFIG_DIR` the mod forwards wins over the process's own), and the project folder is the session's `cwd`; without a `cwd`, only the user settings are cleaned;
  - an entry whose command or arguments hold anything besides the 3.x script (a compound shell command, a wrapper) is kept and counted, never removed in part or whole;
  - an exec-form argument is one whole path, never split as shell text;
  - an entry in 3.x's exact form whose script file does not exist is removed;
  - the backup of the user `settings.json` stays beside it as `settings.json.3x.bak`; backups of project and local files go to the game-bar user folder, one per file, never replaced once written.
- R5. The cleanup never changes the bar's output or delays its first frame and writes nothing when the bar is inert. Each file is rewritten whole or not at all; a file not rewritten is retried at the next start.
- R10. `claude-game-bar retire-3x` stays as a manual command: run by a user, it cleans the user settings and those of the current folder by R4's rules without the plugin gate, and prints what it did. `README.md` tells users who run 3.x from a git clone to run it before pulling.

**What 4.0 keeps reading**

- R6. The bundled games (`game.toml` and skin `.toml` of default, doom and minecraft) live in `games/<game>/`, and the bar finds them there in a checkout and next to an installed binary's folder ancestry as it found `src/games/` before.
- R7. The conformance corpus replays green after its recorded `src\games\` path is rewritten to `games\`; nothing else in a recorded file changes.
- R8. The checks that used to run in JavaScript and that 4.0 still needs keep running in Rust: the mod-to-binary contract (versions, protocol, forwarded environment, Claude Code floor) and the test fixtures read from `test/`.
- R9. CI requires the Rust `lint` job and the three `test` matrix jobs on `master` instead of the 3.x `test` and `e2e` checks.

### Success Criteria

- `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --all --check` pass on all three CI targets with no JavaScript in the repository outside `mod/`.
- `git grep` for the deleted 3.x files (`bin/cli.js`, `src/hook.js`, `src/statusline.js`, `src/daemon.js`, `gamebar-client.sh`, `.test.mjs`, `npm test`) finds them only in `retire.rs`, its tests, `CHANGELOG.md` and the historical `docs/` folders.
- A sandboxed bar started over settings that hold 3.x wiring ends with that wiring gone and a `.3x.bak` next to each changed file, with the first frame already sent.

### Scope Boundaries

**Deferred to follow-up work**

- The 4.0 npm package and its postinstall cleanup (Key Decision 2): there is no 4.0 npm package until the distribution work (4.0 plan PR8/PR9). Until it exists, the npm package `claude-game-bar` on npm stays at 3.1.1, so no npm update removes a script that settings still name.
- The `install` command. The mod's messages (`mod/hooks/index.ts`) keep naming `claude-game-bar install`, which the install work builds; until then `README.md` describes starting the mod from a checkout with `--plugin-dir`.
- The three JavaScript files in `packages/` and the `.js` names in the skins: area A replaces skins and script data forms with Luau and removes both.
- Pre-3.x environment names the mod still forwards (`DOOMBAR_*`, `GAMEBAR_PRESET`, `MUGSHOT_STATE`) and their mirror in `FORWARDED_ENV`. They are not 3.x code but older legacy; removing them touches settings resolution and the corpus's environment reads, and belongs in its own change.
- A CI job for the mod's own tests (`claude plugin test mod`): it needs a Claude Code CLI in CI, which the repository does not set up.

**Considered and not built**

- A visible notice after the cleanup. The bar only removes entries it proves are 3.x's, keeps a `.3x.bak`, and the user would not act on a notice. Evidence that users are confused by vanished 3.x entries would change this.
- Making the multi-file cleanup one transaction, or closing the last window between the re-read and the rename against an editor's save. Each file is all-or-nothing and the next start retries; the owner chose the narrowed window in B3. A reported lost edit would change this.
- Removing one 3.x command from a compound hook while keeping the rest. Such entries are rare and are kept; the user sees them in the manual command's count.

### Sources

- Research dossier for this plan (session scratch, not in the repository), summarized in the Planning Contract.
- `crates/gamebar/src/retire.rs` (rules R4 reuses), `crates/gamebar/src/env.rs:58-81` (package root), `crates/gamebar-core/src/games.rs:179` (registry), `crates/gamebar/src/assets/mod.rs:41-50` (compiled-in manifests), `crates/gamebar-core/tests/corpus.rs:4,151-155` (corpus rule and state compare).

---

## Planning Contract

### Key Technical Decisions

- KTD1. **Games live in `games/` at the repository root.** `Registry::load` joins `games`, and `env::package_root` looks for a `games/` folder in the binary's folder and its ancestors as it looked for `src/games/`. The compiled-in manifests (`include_str!`) and the tests follow. A top-level folder keeps the `target/<profile>/` ancestor search working in a checkout. Compiling the games into the binary would free installs from the folder but is a design change that the install work owns.
- KTD2. **The corpus path rewrite is one mechanical commit.** A script replaces `{package}\\src\\games\\` with `{package}\\games\\` in the 63 `corpus/*/case.json` files and nothing else. The rule in `corpus.rs` and `corpus/divergences.md` that recorded files are never edited gains one dated exception naming this rewrite. The replay proves the rewrite: it compares `scriptState.after` byte for byte, so any other change fails.
- KTD3. **Rust test fixtures move to `crates/gamebar-core/tests/fixtures/`.** The four fixture games, `skins-v2/basic.toml`, `skins-v2/unknown-root-param.toml` and the five `ledger/*.json` signatures move unchanged; `mixed.toml`, `expected-changes.md` and the snapshots are 3.x-only and go.
- KTD4. **The bar runs the retirement on a background thread once its first frame is written and its environment applied.** `retire.rs` gains an entry that takes `Places`, an optional project folder and whether the plugin gate applies, and returns the `Outcome` (R4, R10). The bar builds `Places` from its `Config` (the effective session environment and `Config.inert`), never from the process environment, so in-process tests stay sandboxed; it writes the outcome to stderr only, because stdout is the mod protocol. The payload-reading `run()` and the version gate go. The manual `retire-3x` command calls the same entry with the current folder and no plugin gate.
- KTD9. **Ownership is decided per entry from its exact form.** A shell-form entry is 3.x's only when its whole command is one invocation of a 3.x script (with the interpreter 3.x wrote); an exec-form entry only when its arguments are exactly the 3.x script path, taken whole. The package check by `package.json` stays; when the script file does not exist, an exact-form entry is removed without it (R4).
- KTD10. **Project and local backups go to `<user folder>/backups/`.** The file name carries a short hash of the settings file's absolute path plus its base name, so two projects never collide and a backup is never replaced once written. The user `settings.json` keeps its sibling `.3x.bak`.
- KTD5. **The mod contract check becomes a Rust test.** A test in `crates/gamebar/tests/` reads `mod/.claude-plugin/plugin.json` and `mod/hooks/index.ts` with `include_str!` and checks what `test/install/mod-version.test.mjs` checks: mod `VERSION` equals the manifest version and the workspace version, the forwarded environment names match `FORWARDED_ENV` (less `COLUMNS` and `LINES`), `PROTOCOL` matches, and the manifest's `engines["claude-code"]` is `>=X.Y.Z`.
- KTD6. **The ruleset switch happens at merge time.** The PR deletes `test.yml`, so its `test` and `e2e` contexts never report. Just before merging, the required status checks of the `master` ruleset are set to `lint` and the three `test (…)` matrix contexts through `gh api`, as the owner approved; after the merge the old contexts are not restored.
- KTD7. **The asset packages are untouched.** Their three JavaScript files stay until area A (Key Decisions); only `packages/README.md` changes, for the games path.
- KTD8. **Comments describe 4.0 on its own.** Every comment in `crates/` and `mod/` that cites a deleted file or a "ported from" JavaScript test is reworded to state the behaviour itself. A comment that explains a rule by 3.x's behaviour keeps the rule and drops the comparison. `retire.rs` and its tests keep naming 3.x's files, because that is what they look for.

### High-Level Technical Design

```mermaid
sequenceDiagram
    participant M as Mod (session)
    participant B as bar process
    participant R as retire thread
    participant S as settings files
    M->>B: hello, site, session {cwd}
    B->>M: first frame
    B->>R: start (Places, cwd)
    R->>S: lock, read, rewrite 3.x entries, .3x.bak
    R-->>B: Outcome (stderr only)
    B->>M: later frames, unaffected
```

### Assumptions

- Claude Code reads project settings from the session's working folder at start, so the mod's `session.cwd` names the project whose `.claude/settings*.json` may hold 3.x wiring. A session whose `cwd` is a subfolder with its own `.claude/` would clean that folder's files by the same ownership rules, which only remove 3.x's entries.
- The owner's live checkout and Pi clone run 3.x from git. Pulling `master` there removes the scripts their settings name; with R4's missing-script rule a 4.0 bar with the plugin enabled cleans them, and before that `retire-3x` from a 4.0 build does. The PR description gives the owner these steps.
- Claude Code enforces the plugin's `engines` floor before it loads the mod; the bar drops the version gate on that basis.

---

## Implementation Units

### U1. Move the games to `games/` and rewrite the corpus path

**Goal:** 4.0 reads its bundled games from `games/`, and the corpus still replays.

**Requirements:** R6, R7

**Dependencies:** none

**Files:**
- Move: `src/games/{default,doom,minecraft}/*.toml` → `games/<game>/`
- Modify: `crates/gamebar-core/src/games.rs`, `crates/gamebar/src/env.rs`, `crates/gamebar/src/assets/mod.rs`, `crates/gamebar/src/bar/mod.rs`, `crates/gamebar/src/host/mod.rs`
- Modify: `crates/gamebar-core/tests/games.rs`, `crates/gamebar-core/tests/load.rs`, `crates/gamebar-core/tests/corpus.rs`, `corpus/divergences.md`, `corpus/*/case.json` (63 files)

**Approach:**
1. Move the three game folders with `git mv` and update the registry join, the package-root search and its doc comments (KTD1).
2. Point the compiled-in manifests and the tests at `games/`.
3. Run the scripted path rewrite (KTD2), and add the dated exception to the corpus rule.

**Patterns to follow:** the existing `holds_games` check in `env.rs`; the corpus rule text in `corpus.rs:4`.

**Test scenarios:**
- The production registry test reads every bundled game from `games/<game>/game.toml`.
- The package root of a binary in `target/debug/` is the checkout root, found by its `games/` folder.
- The corpus replays all cases green with the rewritten stamps.
- A rewritten `case.json` differs from its original only in the games path (checked by the rewrite script before writing: the count of replaced occurrences equals the count of `src\\games\\` occurrences, and nothing else changes).

**Verification:** `cargo test --workspace` passes; `git diff --stat` on `corpus/` touches only the 63 `case.json` files.

### U2. Move the Rust test fixtures out of `test/`

**Goal:** no Rust test reads `test/`.

**Requirements:** R8

**Dependencies:** none

**Files:**
- Move: `test/games/fixture-{game,sized,v2,v2-default}/` → `crates/gamebar-core/tests/fixtures/games/`; `test/fixtures/skins-v2/{basic,unknown-root-param}.toml` → `crates/gamebar-core/tests/fixtures/skins-v2/`; `test/ledger/*.json` → `crates/gamebar-core/tests/fixtures/ledger/`
- Modify: `crates/gamebar-core/tests/games.rs`, `crates/gamebar-core/tests/load.rs`, `crates/gamebar-core/tests/ledger.rs`

**Approach:** move with `git mv` (KTD3) and update the joins; the fixture contents do not change.

**Test scenarios:** Test expectation: the existing games, load and ledger tests pass unchanged against the moved fixtures; no new behaviour.

**Verification:** with `test/` absent from the working tree, `cargo test -p gamebar-core` passes.

### U3. Check the mod contract in Rust

**Goal:** the mod and the binary cannot drift apart unnoticed once the JavaScript test is gone.

**Requirements:** R8

**Dependencies:** none

**Files:**
- Create: `crates/gamebar/tests/mod_contract.rs`
- Delete: `test/install/mod-version.test.mjs` (with U5)

**Approach:** KTD5. Parse the TypeScript constants with narrow text matching, as the JavaScript test does; the test fails with a message naming the file and the constant when a constant is not found.

**Patterns to follow:** `test/install/mod-version.test.mjs` for what is checked; `crates/gamebar/src/retire.rs` `include_str!` of the plugin manifest.

**Test scenarios:**
- The mod's `VERSION`, the manifest's `version` and the workspace version are equal.
- The set of `$.env.get('…')` names in `index.ts` equals `FORWARDED_ENV` without `COLUMNS` and `LINES`.
- `PROTOCOL` in `index.ts` equals the binary's protocol constant.
- `engines["claude-code"]` in the manifest has the form `>=X.Y.Z`.

**Execution note:** mutation-check each scenario once (change one constant, see the test fail, revert).

**Verification:** the test passes; each mutation fails it.

### U4. Retire the 3.x wiring from the bar (dropped 19.12.2026)

**Goal:** a 4.0 bar removes a user's 3.x wiring on its own, without touching its frames.

**Requirements:** R4, R5, R10

**Dependencies:** none

**Files:**
- Modify: `crates/gamebar/src/retire.rs`, `crates/gamebar/src/main.rs`, `crates/gamebar/src/bar/mod.rs`
- Test: `crates/gamebar/tests/retire.rs`, `crates/gamebar/tests/bar.rs`

**Approach:**
1. Narrow ownership by KTD9: exact-form entries only, exec-form arguments as whole paths, missing script with exact form removed.
2. Move project and local backups to the user folder by KTD10.
3. Add the entry of KTD4 (`Places`, optional project folder, plugin gate on or off), drop the payload-reading `run()` and the version gate, and make `retire-3x` the manual command of R10 over the current folder.
4. In bar mode, give `Config` the retirement `Places` (from the effective environment and `Config.inert`); once the first frame is written and the environment applied, start one thread that runs the entry with the plugin gate and the session's `cwd` (none: user settings only) and writes the outcome to stderr. Never block the render loop or the exit grace on it.

**Patterns to follow:** the bar's existing background threads (git probe, install-record reconcile) for start and shutdown; the sandbox helpers in `crates/gamebar/tests/retire.rs`.

**Test scenarios:**
- Covers R4. A sandboxed bar (sandbox `CLAUDE_CONFIG_DIR` forwarded by the session's `env` line, `GAMEBAR_USER_DIR`, runtime dir, plugin enabled in the sandbox settings) whose user settings hold the 3.x statusLine and hooks of a sandbox `claude-game-bar` package, plus another package's hook: after the first frame the 3.x entries are gone, the other hook stays, and `settings.json.3x.bak` exists.
- Covers R4. The session `cwd`'s `.claude/settings.local.json` holds 3.x hooks: they are removed, and their backup lies under the user folder's `backups/`, not in the project.
- Covers R4. The plugin is not enabled in any settings file: the files are unchanged.
- Covers R4. The process environment names another config folder than the forwarded one: only the forwarded folder's settings change; the other is byte-identical.
- Covers R4. A session line without `cwd`: the user settings are cleaned, no project file is read.
- Covers R4. A hook `node <pkg>/src/hook.js && other` and an exec-form wrapper that passes the 3.x script among other arguments are kept and counted.
- Covers R4. An exec-form hook whose script path contains a space is removed.
- Covers R4. An exact-form 3.x hook whose script file and package folder no longer exist is removed; a hook of the same form under an existing folder without a `claude-game-bar` `package.json` is kept.
- Covers R5. With the bar inert the same sandbox is unchanged, also when the test runner's own environment lacks `GAMEBAR_INERT`.
- Covers R5. The first frame arrives while another process holds the retire lock; the bar keeps drawing and the settings are unchanged.
- Covers R10. `retire-3x` run in a sandbox folder cleans the user and that folder's settings without the plugin gate and prints the outcome.
- The existing rewrite, link, lock and concurrency tests of `retire.rs` keep passing through the new entry.

**Verification:** `cargo test -p gamebar` passes; the bar tests clean up their processes and temporary directories; no test touches the real `~/.claude`.

### U5. Delete the 3.x code, tests, scripts and workflows

**Goal:** R1 and R2 hold.

**Requirements:** R1, R2

**Dependencies:** U1, U2, U3

**Files:**
- Delete: `src/` (everything left after U1), `bin/`, `test/` (everything left after U2), `scripts/`, `tools/`, `package.json`, `package-lock.json`, `.github/workflows/test.yml`, `.github/workflows/publish.yml`, `.github/workflows/oneshot-cost.yml`
- Modify: `.gitattributes`, `.gitignore`

**Approach:** delete in one commit; drop the `.gitattributes` lines for `test/snapshots` and `*.sh`; keep `node_modules/` in `.gitignore` for the asset publishing job. `packages/` is not touched (KTD7).

**Test scenarios:** Test expectation: none -- deletion only; U1-U3 already moved everything 4.0 reads, and the full workspace test run proves it.

**Verification:** `cargo test --workspace` passes on a clean checkout of the branch; `git ls-files '*.js' '*.mjs' '*.sh' '*.cmd'` lists only the three files under `packages/`.

### U6. Comments describe 4.0 on its own

**Goal:** no comment in `crates/` or `mod/` points at a deleted file or treats 3.x as a peer.

**Requirements:** R3

**Dependencies:** U5

**Files:**
- Modify: comments in `crates/**` and `mod/**` that cite deleted paths or "ported from" JavaScript tests (among them `metrics/ratelimits_tests.rs`, `nodes/mod.rs`, `script/batch.rs`, `script/mod.rs`, `skin_assets.rs`, `raster/glyphs.rs`, `raster/asset_raster.rs`, `bar/events.rs`, `bar/git.rs`, `host/mod.rs`, `assets/mod.rs`, `tests/width.rs`, `tests/script_data.rs`, the `tests/*.rs` "ported from" headers, `mod/hooks/index.ts`)

**Approach:** KTD8. Comments only; no code change. The comment edits in `raster/{glyphs,glyph_render,png}.rs` change the converter id that names the face cache, which only renames a user's cache file.

**Test scenarios:** Test expectation: none -- comment-only change.

**Verification:** `git grep -n -E "3\.x|\.test\.mjs|src/(hook|statusline|daemon|render|kit|metrics|platform|install)"` over `crates/` and `mod/` hits only `retire.rs`, `tests/retire.rs` and the corpus runner's provenance comment; the workspace still builds and tests green.

### U7. Documentation describes only 4.0

**Goal:** a reader of the repository learns how 4.0 works, how to run it from a checkout and how to contribute.

**Requirements:** R3

**Dependencies:** U1, U4, U5

**Files:**
- Modify: `CLAUDE.md`, `README.md`, `CONTRIBUTING.md`, `RELEASING.md`, `docs/architecture.md`, `docs/4.0-drop-ledger.md`, `packages/README.md`, `mod/README.md`, `Cargo.toml` (comment), `.github/workflows/rust.yml` and `publish-assets.yml` (headers), `CHANGELOG.md` (an Unreleased entry)

**Approach:**
1. `CLAUDE.md`: the project overview and layout of 4.0 (crates, mod, games, packages, corpus); no auto-learned rule that names `node`, `npm test` or `npm version`.
2. `README.md`: what the bar is, its requirements (Claude Code with mods), running it from a checkout with `--plugin-dir` until `install` exists, games and skins, and where 3.x users stand (their wiring is removed by the 4.0 bar; 3.1.1 stays on npm; who runs 3.x from a git clone runs `retire-3x` before pulling, R10).
3. `CONTRIBUTING.md`: PR rule with the Rust checks, the corpus as frozen recorded data with the KTD2 exception, adding a game under `games/`, skin format docs citing the Rust sources; the JavaScript worker sections go.
4. `RELEASING.md`: asset packages only, until the distribution work adds the 4.0 release.
5. `docs/architecture.md`: the per-session bar as the architecture; "Retiring 3.x's wiring" rewritten for the bar-start cleanup.
6. `docs/4.0-drop-ledger.md`: closed as done by this removal; the hook-forwarder promise and the open items this removal settles (emoji font, `fix-msys.cmd`) recorded as dropped.
7. `CHANGELOG.md`: an Unreleased entry; no version bump.

**Test scenarios:** Test expectation: none -- documentation.

**Verification:** each file read end to end once against the code; no link points at a deleted file.

---

## Verification Contract

| Check | Command or step | Applies to |
|---|---|---|
| Format and lint | `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings` | every unit |
| Rust tests | `cargo test --workspace` locally with `GAMEBAR_INERT=1` and sandbox `GAMEBAR_RUNTIME_DIR`/`GAMEBAR_USER_DIR`; CI `rust.yml` on Windows msvc, Linux musl x64 and arm64 | every unit |
| Corpus | `crates/gamebar-core/tests/corpus.rs` green after the rewrite | U1 |
| Mutation | U3's constants and U4's removal step each mutated once and caught | U3, U4 |
| Leftovers | `git ls-files` lists no `.js`, `.mjs`, `.sh` or `.cmd`; the grep of U6 is clean | U5, U6 |
| Clean environment | after tests, no `claude-game-bar` process and no `gamebar-*` temporary directory remain | every unit |
| Ruleset | required checks are `lint` and the three `test (…)` contexts | merge (KTD6) |

---

## Definition of Done

- R1-R10 hold, each shown by the check named in the Verification Contract.
- The PR is green on all `rust.yml` jobs, simplified (`ce-simplify-code`) and reviewed (`ce-code-review`), and its description tells the owner how to switch the live checkout before pulling `master`.
- The ruleset requires the Rust checks; the owner said "mergni".
- No code from abandoned approaches is left in the diff, and every test cleans up its processes and temporary directories.
