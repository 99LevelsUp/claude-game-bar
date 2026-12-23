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

- **Objective:** What a skin remembers survives restarts and shows up in every open session within about two seconds, and nothing a script writes can lose or block what other scripts, sessions or a person stored.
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
- R3. Writing `nil` removes the stored value; a declared variable shows its default again within a second.
- R4. Only a variable that differs from what the bar last put into the table counts as changed, so a default that the script leaves alone is never stored.
- R5. `vars = {}` removes every stored variable; replacing `vars` with something that is no table makes a notice and the bar puts the table back.

**What cannot be saved**

- R6. A variable is not saved as a whole when it has the wrong type for its declaration, contains something that is no data (a function, a number that is not finite, a key that is neither a string nor an integer), holds itself, or is deeper than 32 levels.
- R7. When the merged variables would exceed 1 MB or 10 000 entries, the session's changes that grew most are left out one after another until the rest fits; a change that did not grow is never left out.
- R8. A variable that is not saved keeps its value in the script and its earlier value in the file, and does not delay saving or taking over any other variable.
- R9. A notice names the variable and the reason once, and again only after the variable was saved or the reason changed.
- R10. When reading the table runs out of time, the variables that were not read are treated like ones that cannot be saved.

**Sharing between sessions**

- R11. A change is saved within a second. A session has ten saves in reserve and gains one every ten seconds; without a reserve the save waits. The end of the process and a live reload save regardless of the reserve.
- R12. Every session looks once a second whether the file changed and takes over what is new; no saved change may be missed.
- R13. When a session and the file both changed a variable differently since the session last saw the file, the file's value is taken. The unit is the top-level variable.
- R14. `debug` lists the names of variables that are not saved and that lost a conflict, never their values.
- R15. A table that others changed is filled in place, so a reference the script holds stays good; a table that stands in several places is replaced.
- R16. Surfaces are built again only when a value the script sees changed.
- R17. A frame never waits for the file or the lock. Reading the table takes at most about one hundredth of the bar's time; when one reading takes longer than ten milliseconds, the bar reads less often.

**The file**

- R18. `skin-data/<skin>/vars.luau` is one plain table literal of the stored variables, without times or other records, and a person may edit it.
- R19. A save that changes nothing leaves the file alone; any other save writes it anew, without comments.
- R20. A file that the parser refuses or that cannot be read is left untouched with one warning, and nothing is saved until it is repaired or forgotten. A running session keeps the values it has, a new one starts with the defaults, and after the repair the file wins where both have a value.
- R21. A file missing at two looks in a row means that every variable was removed, by hand or by `/game-bar skin forget`. A variable that a session created and never saved is written anew.
- R22. A stored value of the wrong type shows the default and one notice, and stays in the file until something writes the variable.
- R23. `/game-bar skin set` judges type and limits, writes at once under the lock, and says why when it refuses.
- R24. A lock not taken within 50 ms, or a failed write, changes nothing in the session's state; the next second tries again.
- R25. After a memory error the new Luau state starts with the bar's latest reading of the table.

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
- AE2. **Covers R7.** Given a file one entry below the limit, when a session adds a list of ten entries and changes a number, then the number is saved and the list is not; after another session removes enough, the list is saved without the script doing anything.
- AE3. **Covers R13.** Given two sessions that saw `best = 10`, when A saves 12 and B then sets 11 before its look, then B's script sees 12.
- AE4. **Covers R3, R21.** Given a removed variable, when an older session that never touched it looks at the file, then the variable goes there too and does not come back.
- AE5. **Covers R11.** Eight clicks three seconds apart each reach four sessions within two seconds; a script that changes a variable on every run causes at most about 370 saves an hour.
- AE6. **Covers R20.** Given a person saves the file with a missing brace, when sessions go on changing variables, then the file stays as the person left it; once the brace is there, the values of the file show everywhere and changed variables the file does not have are saved.
- AE7. **Covers R4.** Given a default of 3 and nothing stored, when the script reads the variable only, then no file is written.

### Scope Boundaries

Deferred:

- An addition such as `add("wins", 1)` that sums across sessions; it can come later without breaking anything.
- A file for settings apart from the one for what scripts remember.
- Merging inside a table, by field.

### Dependencies / Assumptions

- The Raspberry Pi has not been measured for a look once a second and a reading near the limit. R17 bounds the reading whatever the measurement says.
- A person who saves the file in the instant between the bar's reading and its writing loses the edit.

### Sources / Research

- `docs/ideation/2026-12-23-skin-variables-ideation.md` and `docs/ideation/2026-12-23-skin-variables-cases.md`: the six ideas, the models and the simulation behind R7, R11 and R14.
- `crates/gamebar-core/src/lua/vars.rs`, `crates/gamebar-core/src/lua/literal.rs`, `crates/gamebar/src/vars_store.rs` on the branch of pull request 187: the code to replace. The literal parser and writer, the bounded reader and the lock with its 50 ms stay useful. `crates/gamebar/src/rates_writer.rs` shows file work on a thread of its own.
