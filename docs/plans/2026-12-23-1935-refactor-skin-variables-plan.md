---
title: Skin variables - Plan
type: refactor
date: 2026-12-23
topic: skin-variables
artifact_contract: ce-unified-plan/v1
product_contract_source: ce-brainstorm
execution: code
---

# Skin variables - Plan

## Goal Capsule

- **Objective:** What a skin remembers survives restarts and shows up in every open session within about two seconds. A mistake in one variable costs only that variable.
- **Means:** Replace the merge by change times with a comparison of three states: what the session last saw in the file, what its script has now, and what the file has now.
- **Product authority:** The owner's decisions of 23.12.2026, recorded in SCR-10 and D9 of `docs/spec/4.0-spec.md`. This plan replaces KTD17, the last sentence but one of KTD4 and unit U20 of `docs/plans/2026-12-20-2335-feat-m1-skin-platform-plan.md`.
- **Open blockers:** None.

## Product Contract

### Summary

Scripts write into `vars` like into any table. Once a second the bar compares the table with the file, saves what the script changed and takes over what others changed. What cannot be saved stays with the script and is only not saved.

### Problem Frame

The present implementation compares the table with a copy after every run of a script, records an edit with its time for each variable, puts refused values back and merges by time. Eleven review rounds of pull request 187 found defects in it, several of them in the fix of the round before. Two assumptions cause most of them: that changes of any age can be merged by wall clock, which needs a memory of removals, and that the script's table must always hold exactly what is kept, which needs a verdict on each write in some order.

No release contains the code and the bar does not call it yet, so its interface and its file format are free to change.

### Key Decisions

- **Scripts write directly into the table.** (session-settled: user-directed — chosen over a read-only `vars` changed by a call: natural in Lua.) Governs R1, R6, R8.
- **What is already in the file wins a conflict.** (session-settled: user-approved — chosen over the later save and over the newest time: the session that loses is the one that notices, and no clock takes part.) Governs R13.
- **Changes spread within about two seconds.** (session-settled: user-approved — chosen over a save every ten seconds: the owner expects a saved variable to reach the other sessions like an event.) Governs R11, R12.
- **A lost conflict makes no notice.** (session-settled: user-approved — chosen over a notice each time: a script that writes on every run would show one all the time.) Governs R14.
- **Deleting the file means forgetting, also for running sessions.** (session-settled: user-approved — chosen over sessions writing their values back.) Governs R21.

### Requirements

**What a script sees and writes**

- R1. `vars` is an ordinary global table that scripts read and change at any depth without a call, so `vars.count += 1`, `table.insert(vars.list, x)` and `pairs(vars)` work.
- R2. A variable shows its stored value, else the manifest's default, else `nil`.
- R3. Writing `nil` removes the stored value. The script sees `nil` until the removal is saved, then the default of a declared variable.
- R4. What counts is the table as the bar finds it when it reads. A variable is changed when it differs from what the bar last put there, so a default that the script leaves alone is never stored, and a write that leaves the same value is no change.
- R5. The table that the global `vars` holds at a reading is the one that counts, so `vars = {}` removes every stored variable. When `vars` is no table, a notice shows and the last table comes back.

**What cannot be saved**

- R6. A variable is not saved as a whole when it has the wrong type for its declaration, contains something that is no data (a function, a number that is not finite, a key that is neither a string nor an integer), holds itself, or is deeper than 32 levels.
- R7. When the merged variables would exceed 1 MB as the bar writes them, or 10 000 entries, the session's changes that grew most in the exceeded measure against the file are left out one after another, by name when equal, until the rest fits. A change that did not grow is never left out.
- R8. A variable that is not saved keeps its value in the script and its earlier value in the file, and does not delay saving or taking over any other variable.
- R9. A notice names the variable and the reason, once in a session for each. Names from scripts are shown shortened and without control characters.
- R10. Numbers, booleans and texts of up to 100 bytes are read every time, larger values for up to 50 ms. A variable it did not reach is not taken for removed, and the next reading starts there. What earlier readings found of it is kept while all changes together stay within four times the limits. A single variable that takes a whole reading cannot be saved, and the next reading starts after it. So every variable gets its turn.

**Sharing between sessions**

- R11. A change is saved within a second. A session has ten saves in reserve and gains one every ten seconds; without a reserve the save waits. The end of the process and a live reload save regardless of the reserve and try for up to a quarter of a second. What cannot be saved then is lost with the process, and goes on as a change after a reload.
- R12. Every session looks once a second at the file's content and takes over what is new, also while it cannot save itself. What was changed and changed back between two looks is not seen.
- R13. When a session and the file both changed a variable differently since the session last saw the file, the file's value is taken, also over what the script wrote while the save was running. When both came to the same value there is no conflict. The unit is the top-level variable.
- R14. `debug` lists the names of variables that are not saved and that lost a conflict, never their values.
- R15. A table that others changed is filled in place at every depth, so a reference the script holds stays good. A table is replaced instead when it is frozen, stands in several places within `vars`, or could not be read. Filling and reading call no code of the script.
- R16. Surfaces are built again only when a value the script sees changed.
- R17. A frame never waits for the file or the lock. Reading the table and putting others' values into it take together at most about one hundredth of the time: after one that took longer than ten milliseconds the bar waits a hundred times as long.

**The file**

- R18. `skin-data/<skin>/vars.luau` is one plain table literal of the stored variables, without times or other records, read by a parser for literals only. A person may edit it. A file is refused when it is over 1 MB as it is or as the bar would write it.
- R19. A save that changes nothing leaves the file alone; any other save writes it anew, without comments.
- R20. A file that the parser refuses or that cannot be read, at two looks in a row, makes one warning. It is never overwritten and nothing is saved until it is repaired or forgotten. A running session keeps its values, a new one starts with the defaults. After the repair a running session goes on from the file as it last saw it; for one that never saw it, every value in the file wins.
- R21. A file that a session saw and that is missing at two looks in a row means that every variable was removed, by hand or by `/game-bar skin forget`. Nothing is saved between the two. What a session created and never saved is written anew. A session that never saw a file writes one at once.
- R22. A stored value of the wrong type shows the default and one notice, and stays in the file until something writes the variable.
- R23. `/game-bar skin set` judges type and limits, writes at once under the lock, and says why when it refuses.
- R24. Every writer takes the skin's lock, reads the file again under it, merges with what it finds and replaces the file atomically. After a lock not taken within 50 ms or a failed write the session's changes stay its changes, and the next second tries again.
- R25. After a memory error the new Luau state starts with the file's variables and this session's changes as of the latest reading, as far as they were data.

**Guidance**

- R26. The author guide says that every session of a skin shares `vars`, that a variable written on every run mostly loses to the other sessions, and that running counters across sessions do not add up.

### Key Flows

- F1. A click changes a colour
  - **Trigger:** `on_click` sets `vars.color`.
  - **Steps:** The next look finds the change, saves it under the lock, and the other sessions find the changed file at their next look and build their surfaces again.
  - **Covered by:** R11, R12, R16.
- F2. One look

```mermaid
flowchart TB
  L[Once a second] --> F{File readable?}
  F -->|no| K[Keep everything, save nothing]
  F -->|yes| C{Per variable: who changed it since the last look?}
  C -->|nobody| N[Nothing]
  C -->|only the file| T[Script gets the file's value]
  C -->|only the script| S{Can it be saved?}
  C -->|both| T
  S -->|yes| W[Write it to the file]
  S -->|no| H[Leave it with the script, notice once]
```

### Acceptance Examples

- AE1. **Covers R6, R8, R9.** Given `vars.log` has a function in it and `vars.count` changed, when a second passes, then the file has the new `count` and the old `log`, the script still sees its own `log`, and one notice names `log`.
- AE2. **Covers R7.** Given a file one entry below the limit, when a session adds a list of ten entries and changes a number, then the number is saved and the list is not. After another session removes enough, the list is saved without the script doing anything.
- AE3. **Covers R13.** Given two sessions that saw `best = 10`, when A saves 12 and B then sets 11 before its look, then B's script sees 12.
- AE4. **Covers R3, R21.** Given a removed variable, when an older session that never touched it looks at the file, then the variable goes there too and does not come back.
- AE5. **Covers R11.** Eight clicks three seconds apart each reach four sessions within two seconds; a script that changes a variable on every run causes at most about 370 saves an hour.
- AE6. **Covers R20.** Given a person saves the file with a missing brace while a session goes on changing variables, then the file stays as the person left it. Once the brace is there, the session takes the person's changes and saves those of its own that the person did not touch.
- AE7. **Covers R4.** Given a default of 3 and nothing stored, when the script reads the variable only, then no file is written.

- AE8. **Covers R3.** Given `size` with the default 3 and the stored value 7, when the script writes `nil` while the lock is held, then the script sees `nil`, the file keeps 7, and after the lock is free the file has no `size` and the script sees 3.
- AE9. **Covers R13, R24.** Given a save of `x = 1` is running, when the script sets 2, then the file gets 1 and with the next save 2; when another session's 5 was already in the file, both end with 5.

### Scope Boundaries

Deferred:

- An addition such as `add("wins", 1)` that sums across sessions; it can come later without breaking anything.
- A file for settings apart from the one for what scripts remember.
- Merging inside a table, by field.

### Dependencies / Assumptions

- The Raspberry Pi has not been measured for a look once a second and a reading near the limit. R17 bounds the reading whatever the measurement says.
- A person who saves the file in the instant between the bar's reading and its writing loses the edit.
- Of the names that are neither in the file nor declared, a reading looks at 20 000, twice as many as can be saved.
- One plain table cannot tell a variable that was never there from one that came and went between two looks. A value that a session created meanwhile is then written.
- A reading near the limits can hold one frame for up to 50 ms, at most once in five seconds.

### Sources / Research

- `docs/ideation/2026-12-23-skin-variables-ideation.md` and `docs/ideation/2026-12-23-skin-variables-cases.md`: the six ideas, the models and the simulation behind R7, R11 and R14.
- `crates/gamebar-core/src/lua/vars.rs`, `crates/gamebar-core/src/lua/literal.rs`, `crates/gamebar/src/vars_store.rs` on the branch of pull request 187: the code to replace. The literal parser and writer, the bounded reader and the lock with its 50 ms stay useful. `crates/gamebar/src/rates_writer.rs` shows file work on a thread of its own.

## Planning Contract

### Key Technical Decisions

- KTD1. **One pure function merges.** `merge(base, changes, file)` lives in the core, does no I/O and returns the merged variables and what was left out with the reason. A look and a save call the same function, a save writes its result. Everything the earlier implementation decided by time follows from comparing the three. Governs R7, R13.
- KTD2. **The script's side keeps `base` and `changes`.** `base` is the file as last seen, `changes` what the latest reading found to differ from what `base` shows, a removal as none. After an answer from the file, each variable whose value in the file is no longer that of `base` is settled: equal to the change that was sent, it is saved, and only a default comes back where the script has nothing; else the file's value goes into the table. `changes` survives an answer that settled nothing, a reading that did not reach the variable, and a new Luau state; a refused value takes the place of an earlier change. Governs R3, R4, R10, R13, R24, R25.
- KTD3. **One job at a time goes to a thread that owns the file.** The answer is the file as it is after the job, never what the bar would have liked to write: with nothing written it is what was read, and with nothing readable, or a file missing for the first time, it is `base` again. The next job is sent only after the answer to the last one was applied, so answers cannot come out of order, and a new Luau state takes the answer to a job of the old one. The end of the process waits for the running job, reads the table once more, and waits for one last job. Governs R11, R17, R20, R21, R24.
- KTD4. **A look reads the content, not the file's times.** The thread keeps the bytes it last read and parses only when they differ, so nothing depends on the resolution of file times. Governs R12.
- KTD5. **One measure of size.** Bytes are those of the text the bar would write, in which each variable has a line with its key that depends on no other. Entries are counted where a table stands. The same function judges the file that is read and the one to be written, so whatever the bar writes, it can read. Governs R7, R18.
- KTD6. **Every reading reads the whole table within limits.** The bounded reader stays: raw access, each variable at most 1 MB, 10 000 entries and 32 levels. Small values are read every time; the larger ones take turns for at most 50 ms and four times those limits, from where the last reading stopped. Governs R6, R10, R17.

### High-Level Technical Design

```mermaid
sequenceDiagram
  participant S as Script's table
  participant L as Luau thread
  participant T as File thread
  L->>S: read, at most once a second, if a script ran
  L->>T: base, changes, may it write
  T->>T: read the file (under the lock when writing), merge, write if new
  T->>L: the file's variables, what was left out, a warning
  L->>S: put in what others changed
```

### Assumptions

- PR4 calls the synchronisation once per wake of the bar and lets the end of the process and a reload call its last save.
- `/game-bar skin set`, `forget` and `debug` come with their commands in PR5 and use `merge`, the lock and the lists of names from here.

## Implementation Units

### U1. The merge

**Goal:** `merge` and the measure of size, without I/O. **Requirements:** R7, R13, R18.
**Files:** create `crates/gamebar-core/src/lua/vars_merge.rs`; test `crates/gamebar-core/tests/vars_merge.rs`; export from `crates/gamebar-core/src/lua/mod.rs`.
**Test scenarios:** the four rows of the comparison, with a missing value as a value; both sides changed to the same value; left out by bytes, by entries, and when one grows while the other shrinks; equal growth goes by name; a swap that fits only as a whole; a merged document never exceeds the limits when the file did not; all combinations of two sessions and two variables settle; random documents are independent of the order in which changes are given.

### U2. The script's side

**Goal:** Replace the edits, times and put-back of `vars.rs` by reading, answering and filling in place. **Requirements:** R1 to R6, R8 to R10, R14 to R16, R22, R25. **Dependencies:** U1.
**Files:** modify `crates/gamebar-core/src/lua/vars.rs`, `mod.rs`, `scheduler.rs`; test `crates/gamebar-core/tests/lua_vars.rs`.
**Test scenarios:** AE1, AE3, AE7, AE8 on the script's side; `+=`, `table.insert` and `pairs`; a write during a save; a reference to a nested table after others changed it; a child shared by two variables, a frozen table, a table with a metatable whose functions would raise; `vars = {}` with an old reference, `vars = 5`; more to read than fits the time, with every variable reached after some readings and none taken for removed; a restart after a memory error with a change that was not saved; surfaces built again only when something shown changed; a key with control characters in a notice.

### U3. The file

**Goal:** Replace `vars_store.rs` by reading, judging and writing the plain table. **Requirements:** R12, R18 to R21, R24. **Dependencies:** U1.
**Files:** modify `crates/gamebar/src/vars_store.rs`; test `crates/gamebar/tests/vars_store.rs`.
**Test scenarios:** two stores that change different variables, the same one, and remove one; an unchanged save leaves the bytes with a comment alone; a held lock and a failed write still bring others' changes and lose none of the own; an invalid file at one look and at two, repaired with and without the variable, for a store that saw the file and one that did not; a file missing at one look and at two, and at the start; a file that is only too large as the bar would write it; the largest file the bar writes reads back.

### U4. The rhythm

**Goal:** The thread, the reserve of saves and the one-second look, as one value that the bar steps. **Requirements:** R11, R12, R17, R24. **Dependencies:** U2, U3.
**Files:** create `crates/gamebar/src/vars_sync.rs`; modify `crates/gamebar/src/lib.rs`; test `crates/gamebar/tests/vars_sync.rs`.
**Test scenarios:** AE5 and AE9 with a clock the test moves; a held lock does not hold up a step; a script that writes on every run stays within the reserve; a write that failed takes nothing from the reserve; the last save has the script's last change although a job was running; a script that failed to load and comes back later.

## Verification Contract

- `cargo fmt --all --check`, clippy with warnings as errors, `cargo test --workspace`, the mod's checks as in the M1 plan.
- Mutations of `vars_merge.rs`, `vars.rs`, `vars_store.rs` and `vars_sync.rs` are caught by the tests or are equivalent.
- The time of a reading near the limits is measured on the Raspberry Pi with the measurements of PR4; R17 holds whatever comes out.

## Definition of Done

- The earlier code for change times, remembered removals, forgetting and putting back is gone, and so are its tests.
- SCR-10 and the code agree sentence by sentence.
- An external review of the area returns no blocker and no major finding that survives a check against the code.
