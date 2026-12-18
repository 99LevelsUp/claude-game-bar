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

## Goal Capsule

- **Objective:** The repository holds only the 4.0 bar, so every change, test run and document is about the bar users will run from now on. A user who still has 3.x wired into Claude Code's settings loses that wiring the first time a 4.0 bar starts, and never ends up with hooks that point at files that are gone.
- **Means:** Delete every 3.x file and workflow, move what 4.0 still reads out of the 3.x folders, and let the 4.0 bar run the existing 3.x retirement rule at its start (KTD4).
- **Product authority:** The owner. Decisions dated 18.12.2026 ("verze 3 ať zmizí beze stop. král je mrtev, ať žije král").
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

### Requirements

**Removal**

- R1. The repository holds no 3.x code: no JavaScript or shell bar (`src/`), no `bin/cli.js`, no JavaScript tests, snapshots or helpers under `test/`, no `scripts/*.mjs`, no `tools/fix-msys.cmd`, no root `package.json` or `package-lock.json`, and no JavaScript skin scripts under `packages/<game>/scripts/` or `packages/minecraft/conversations/`. The TypeScript mod (`mod/`) and the asset packages' `package.json` files are 4.0 and stay.
- R2. No 3.x workflow remains: `test.yml`, `publish.yml` and `oneshot-cost.yml` are gone, and the remaining workflows say nothing about 3.x.
- R3. Nothing written in the repository describes 3.x as current or points at a deleted file: code comments in `crates/` and `mod/`, `CLAUDE.md`, `README.md`, `CONTRIBUTING.md`, `RELEASING.md`, `docs/architecture.md`, `docs/4.0-drop-ledger.md`, `packages/README.md`, `mod/README.md`, `Cargo.toml`, `.gitattributes` and the workflow headers. `CHANGELOG.md`, `docs/BACKLOG.md`, `docs/ideation/` and `docs/plans/` are history and stay. `retire.rs` and its tests are the one place that knows what 3.x wrote.

**Cleanup at the user**

- R4. A 4.0 bar, once per start and after its first frame, removes the 3.x statusLine and hook entries from the user, project and local settings files of its session, by the ownership, link, backup and lock rules `retire.rs` implements today. The plugin and Claude Code version gates of the `retire-3x` mode do not apply: a running bar proves both.
- R5. The cleanup never changes the bar's output or delays its first frame, writes nothing with `GAMEBAR_INERT=1`, and a failure leaves the settings as they were and is retried at the next start.

**What 4.0 keeps reading**

- R6. The bundled games (`game.toml` and skin `.toml` of default, doom and minecraft) live in `games/<game>/`, and the bar finds them there in a checkout and next to an installed binary's folder ancestry as it found `src/games/` before.
- R7. The conformance corpus replays green after its recorded `src\games\` path is rewritten to `games\`; nothing else in a recorded file changes.
- R8. The checks that used to run in JavaScript and that 4.0 still needs keep running in Rust: the mod-to-binary contract (versions, protocol, forwarded environment, Claude Code floor) and the test fixtures read from `test/`.
- R9. CI requires the Rust `lint` job and the three `test` matrix jobs on `master` instead of the 3.x `test` and `e2e` checks.

### Success Criteria

- `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --all --check` pass on all three CI targets with no JavaScript in the repository outside `mod/`.
- `git grep` for the deleted paths (`src/`, `bin/cli.js`, `test/`, `scripts/`, `hook.js`, `statusline.js`, `daemon.js`, `npm test`) finds them only in `retire.rs`, its tests, `CHANGELOG.md` and the historical `docs/` folders.
- A sandboxed bar started over settings that hold 3.x wiring ends with that wiring gone and a `.3x.bak` next to each changed file, with the first frame already sent.

### Scope Boundaries

**Deferred to follow-up work**

- The 4.0 npm package and its postinstall cleanup (Key Decision 2): there is no 4.0 npm package until the distribution work (4.0 plan PR8/PR9). Until it exists, the npm package `claude-game-bar` on npm stays at 3.1.1, so no npm update removes a script that settings still name.
- The `install` command. The mod's messages (`mod/hooks/index.ts`) keep naming `claude-game-bar install`, which the install work builds; until then `README.md` describes starting the mod from a checkout with `--plugin-dir`.
- The `.js` script names inside the skins (`games/doom/doom.toml`, `games/minecraft/minecraft.toml`) and `script::data_form_path`: the data forms run from the `.toml` next to the named `.js`, so deleting the `.js` files changes nothing at runtime. Area A replaces skins and script data forms with Luau and removes the naming with them.
- Pre-3.x environment names the mod still forwards (`DOOMBAR_*`, `GAMEBAR_PRESET`, `MUGSHOT_STATE`) and their mirror in `FORWARDED_ENV`. They are not 3.x code but older legacy; removing them touches settings resolution and the corpus's environment reads, and belongs in its own change.
- A CI job for the mod's own tests (`claude plugin test mod`): it needs a Claude Code CLI in CI, which the repository does not set up.

**Considered and not built**

- A visible notice after the cleanup. The bar only removes entries it proves are 3.x's, keeps a `.3x.bak`, and the user would not act on a notice. Evidence that users are confused by vanished 3.x entries would change this.
- Keeping the `retire-3x` command line mode. Its only callers were the 3.x forwarders, which are not built. The npm postinstall in the distribution work may bring a command back, with the gates that context needs.

### Sources

- Research dossier for this plan (session scratch, not in the repository), summarized in the Planning Contract.
- `crates/gamebar/src/retire.rs` (rules R4 reuses), `crates/gamebar/src/env.rs:58-81` (package root), `crates/gamebar-core/src/games.rs:179` (registry), `crates/gamebar/src/assets/mod.rs:41-50` (compiled-in manifests), `crates/gamebar-core/tests/corpus.rs:4,151-155` (corpus rule and state compare).

---

## Planning Contract

### Key Technical Decisions

- KTD1. **Games live in `games/` at the repository root.** `Registry::load` joins `games`, and `env::package_root` looks for a `games/` folder in the binary's folder and its ancestors as it looked for `src/games/`. The compiled-in manifests (`include_str!`) and the tests follow. A top-level folder keeps the `target/<profile>/` ancestor search working in a checkout. Compiling the games into the binary would free installs from the folder but is a design change that the install work owns.
- KTD2. **The corpus path rewrite is one mechanical commit.** A script replaces `{package}\\src\\games\\` with `{package}\\games\\` in the 63 `corpus/*/case.json` files and nothing else. The rule in `corpus.rs` and `corpus/divergences.md` that recorded files are never edited gains one dated exception naming this rewrite. The replay proves the rewrite: it compares `scriptState.after` byte for byte, so any other change fails.
- KTD3. **Rust test fixtures move to `crates/gamebar-core/tests/fixtures/`.** The four fixture games, `skins-v2/basic.toml`, `skins-v2/unknown-root-param.toml` and the five `ledger/*.json` signatures move unchanged; `mixed.toml`, `expected-changes.md` and the snapshots are 3.x-only and go.
- KTD4. **The bar runs the retirement on a background thread after the first frame.** `retire.rs` gains an entry for the bar that takes `Places` and the session's project folder (the `cwd` of the mod's `session` line, the same folder Claude Code reads project settings from) and skips the version and plugin gates (R4). It returns the `Outcome`, which the bar writes to stderr only; stdout is the mod protocol. The `retire-3x` command line mode, `run()`, the version-floor parse used only by that gate, and the plugin gate go, with their tests; the rewrite, ownership, link and lock rules and their tests stay. Owner decision of 18.12.2026 that a plugin enabled in any settings file is enough is superseded by this: the gate no longer exists.
- KTD5. **The mod contract check becomes a Rust test.** A test in `crates/gamebar/tests/` reads `mod/.claude-plugin/plugin.json` and `mod/hooks/index.ts` with `include_str!` and checks what `test/install/mod-version.test.mjs` checks: mod `VERSION` equals the manifest version and the workspace version, the forwarded environment names match `FORWARDED_ENV` (less `COLUMNS` and `LINES`), `PROTOCOL` matches, and the manifest's `engines["claude-code"]` is `>=X.Y.Z`.
- KTD6. **The ruleset switch happens at merge time.** The PR deletes `test.yml`, so its `test` and `e2e` contexts never report. Just before merging, the required status checks of the `master` ruleset are set to `lint` and the three `test (…)` matrix contexts through `gh api`, as the owner approved; after the merge the old contexts are not restored.
- KTD7. **The packages' JavaScript goes, the packages stay.** `packages/doom/scripts/mugshot.js`, `packages/minecraft/scripts/hotbar-highlight.js` and `packages/minecraft/conversations/minecraft.js` are deleted and dropped from their `package.json` `files`. The `.toml` data forms stay. No asset package version is bumped here (never bump a version); the next published asset version simply lacks them, and the pinned 1.1.0 tarballs keep working.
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

- Claude Code reads project settings from the session's working folder at start, so the mod's `session.cwd` names the project whose `.claude/settings*.json` may hold 3.x wiring. Where it differs, only the user settings are cleaned, which is where `claude-game-bar install` wrote by default.
- The owner's live checkout (`claude-game-bar`, wired as a 3.x bar through its `.claude/settings.local.json`) is not on `master`. Pulling `master` there after the merge would remove the scripts its settings name. The PR description gives the owner the steps to switch that checkout first.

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

### U4. Retire the 3.x wiring from the bar

**Goal:** a 4.0 bar removes a user's 3.x wiring on its own, without touching its frames.

**Requirements:** R4, R5

**Dependencies:** none

**Files:**
- Modify: `crates/gamebar/src/retire.rs`, `crates/gamebar/src/main.rs`, `crates/gamebar/src/bar/mod.rs`
- Test: `crates/gamebar/tests/retire.rs`, `crates/gamebar/tests/bar.rs`

**Approach:**
1. Add the bar entry to `retire.rs` (KTD4): `Places` plus a project folder in, `Outcome` out, no gates, no stdout.
2. In bar mode, once the first frame is sent, start a thread that runs it with `Places::from_env()` and the session's `cwd`, and writes the outcome to stderr. Skip it when the session has no `cwd` line yet; never block the render loop on it.
3. Remove the `retire-3x` mode from `main.rs`, `run()`, the version and plugin gates and their outcomes, and the tests that only covered them; reword the module doc.

**Patterns to follow:** the bar's existing background threads (git probe, install-record reconcile) for start and shutdown; the sandbox helpers in `crates/gamebar/tests/retire.rs`.

**Test scenarios:**
- Covers R4. A sandboxed bar (sandbox `CLAUDE_CONFIG_DIR`, `GAMEBAR_USER_DIR`, runtime dir) whose user settings hold the 3.x statusLine and hooks of a sandbox `claude-game-bar` package, plus another package's hook: after the first frame the 3.x entries are gone, the other hook stays, and `settings.json.3x.bak` exists.
- Covers R4. The session `cwd`'s `.claude/settings.local.json` holds 3.x hooks: they are removed the same way.
- Covers R5. With `GAMEBAR_INERT=1` the same sandbox is unchanged.
- Covers R5. The first frame arrives while another process holds the retire lock; the settings are unchanged after the lock wait and the bar keeps drawing.
- The existing rewrite, ownership, link, backup and concurrency tests of `retire.rs` keep passing through the new entry.

**Verification:** `cargo test -p gamebar` passes; the bar tests clean up their processes and temporary directories; no test touches the real `~/.claude`.

### U5. Delete the 3.x code, tests, scripts and workflows

**Goal:** R1 and R2 hold.

**Requirements:** R1, R2

**Dependencies:** U1, U2, U3

**Files:**
- Delete: `src/` (everything left after U1), `bin/`, `test/` (everything left after U2), `scripts/`, `tools/`, `package.json`, `package-lock.json`, `.github/workflows/test.yml`, `.github/workflows/publish.yml`, `.github/workflows/oneshot-cost.yml`
- Delete: `packages/doom/scripts/mugshot.js`, `packages/minecraft/scripts/hotbar-highlight.js`, `packages/minecraft/conversations/minecraft.js`
- Modify: `packages/doom/package.json`, `packages/minecraft/package.json` (`files`), `.gitattributes`, `.gitignore`

**Approach:** delete in one commit (KTD7); drop the `.gitattributes` lines for `test/snapshots` and `*.sh`; keep `node_modules/` in `.gitignore` for the asset publishing job.

**Test scenarios:** Test expectation: none -- deletion only; U1-U3 already moved everything 4.0 reads, and the full workspace test run proves it.

**Verification:** `cargo test --workspace` passes on a clean checkout of the branch; `git ls-files '*.js' '*.mjs' '*.sh' '*.cmd'` lists nothing.

### U6. Comments describe 4.0 on its own

**Goal:** no comment in `crates/` or `mod/` points at a deleted file or treats 3.x as a peer.

**Requirements:** R3

**Dependencies:** U5

**Files:**
- Modify: comments in `crates/**` and `mod/**` that cite deleted paths or "ported from" JavaScript tests (among them `metrics/ratelimits_tests.rs`, `nodes/mod.rs`, `script/batch.rs`, `script/mod.rs`, `skin_assets.rs`, `raster/glyphs.rs`, `raster/asset_raster.rs`, `bar/events.rs`, `bar/git.rs`, `host/mod.rs`, `assets/mod.rs`, `tests/width.rs`, `tests/script_data.rs`, the `tests/*.rs` "ported from" headers, `mod/hooks/index.ts`)

**Approach:** KTD8. Comments only; no code change. The comment edits in `raster/{glyphs,glyph_render,png}.rs` change the converter id that names the face cache, which only renames a user's cache file.

**Test scenarios:** Test expectation: none -- comment-only change.

**Verification:** `git grep -n -E "3\.x|\.mjs|src/(hook|statusline|daemon|render|kit|metrics|platform|install)"` over `crates/` and `mod/` hits only `retire.rs`, `tests/retire.rs` and the corpus provenance notes; the workspace still builds and tests green.

### U7. Documentation describes only 4.0

**Goal:** a reader of the repository learns how 4.0 works, how to run it from a checkout and how to contribute.

**Requirements:** R3

**Dependencies:** U1, U4, U5

**Files:**
- Modify: `CLAUDE.md`, `README.md`, `CONTRIBUTING.md`, `RELEASING.md`, `docs/architecture.md`, `docs/4.0-drop-ledger.md`, `packages/README.md`, `mod/README.md`, `Cargo.toml` (comment), `.github/workflows/rust.yml` and `publish-assets.yml` (headers), `CHANGELOG.md` (an Unreleased entry)

**Approach:**
1. `CLAUDE.md`: the project overview and layout of 4.0 (crates, mod, games, packages, corpus); no auto-learned rule that names `node`, `npm test` or `npm version`.
2. `README.md`: what the bar is, its requirements (Claude Code with mods), running it from a checkout with `--plugin-dir` until `install` exists, games and skins, and where 3.x users stand (their wiring is removed by the 4.0 bar; 3.1.1 stays on npm).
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

- R1-R9 hold, each shown by the check named in the Verification Contract.
- The PR is green on all `rust.yml` jobs, simplified (`ce-simplify-code`) and reviewed (`ce-code-review`), and its description tells the owner how to switch the live checkout before pulling `master`.
- The ruleset requires the Rust checks; the owner said "mergni".
- No code from abandoned approaches is left in the diff, and every test cleans up its processes and temporary directories.
