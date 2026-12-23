---
date: 2026-12-23
topic: skin-variables
focus: new ways to keep a skin's variables, after eleven review rounds kept finding defects in the present one
mode: repo-grounded
---

# Ideation: Keeping a skin's variables

## Grounding Context

A skin has one global table `vars` for its lasting data and its user's parameters (SCR-10 in `docs/spec/4.0-spec.md`). Several sessions of a skin run at once, each in its own process, with no server between them. The variables lie in one Luau table literal that a person may edit.

The present implementation is on the branch of pull request 187: 743 lines in `crates/gamebar-core/src/lua/vars.rs` and 365 in `crates/gamebar/src/vars_store.rs`, with 994 lines of tests in files of their own. After each run of a script it compares the table with a copy, records an edit with its time for every variable that differs, puts refused values back into the script's table, and merges the edits into the file by time. No release contains it and the bar does not use it yet, so everything about it may still change.

Review rounds 3 to 11 each found defects in it, several of them in the fix of the round before. They fall into six classes:

1. **Reading.** A small table used in many places grows without bound when it is copied, and a limit on reading made the order of a hash table decide what is kept.
2. **Limits on the whole.** Values judged one by one refuse a swap that fits, and putting a refused value back can itself fail.
3. **Removals.** Remembering what was removed grows without bound, and every limit on that memory brings a value back or loses one.
4. **Unsaved changes.** They pile up while the file cannot be written, and trimming them lost live data.
5. **Time.** The merge rests on wall clocks, a time beside each value and the file's modification time.
6. **Edits by hand.** The file holds two tables that a person must keep in step, and a deleted file was written again by an older change.

Two assumptions produce most of this. The first is that changes of any age can be merged by time: a file that lacks a variable looks the same whether it was removed or never there, so the difference has to be remembered for as long as an older change may still arrive. The second is that the script may write anything into a table and the bar repairs it afterwards, which forces a verdict on each value, in some order, with memory that may be gone.

Other programs met the same problems. World of Warcraft writes an addon's variables only at logout and reload. Neovim merges its shared data file without records of deletions, so a global variable leaves the file only by hand. Roblox gives a script the stored value and asks for the new one. Visual Studio Code keeps settings apart from state. A synchronisation client that lost its base state brought deletions back.

## Topic Axes

- How the bar learns what the script wrote
- What a limit protects, and what happens at it
- Who is right when several sessions write
- What lies on disk
- What happens when something fails

## Ranked Ideas

The two differences that separate the ideas most are what a skin's author or user gives up and which mechanism goes away. The placement is a judgement and only illustrative.

| Idea | What the author or user gives up | What goes away |
|---|---|---|
| 1. Compare with what this session last saw | The newest change no longer wins a conflict; what is already in the file does | Times, records of removals, the list of pending edits, guessing at edits by hand |
| 2. `vars` is read-only and a call changes it | `vars.x = value` and changing a stored table in place | Comparing after each run, the copy, the choice of what to keep, putting values back |
| 3. Judge the whole at the save | One variable that is too large stops the saving of all | The choice of what to keep, putting values back for a limit |
| 4. Settings apart from state | A script can no longer change a setting | Every conflict between a script and a person |
| 5. Settings only in the first release | Anything a skin wants to remember, until later | Nearly everything |
| 6. Counters and records merge by meaning | Plain assignment for these variables | Nothing; it repairs a loss outside the six classes |

Idea 1 says how sessions share, ideas 2 and 3 are two answers to how the bar learns of a change. Ideas 1 and 2 together make the strongest design; 1 and 3 together keep the table as authors would expect it, with more cases to settle. The others can be added or stand in their place.

### 1. Compare with what this session last saw

**Description:** A session keeps two documents: `base`, the stored variables as it last read or wrote them in the file, and `mine`, the stored variables as they are for this session. At a save it takes the lock, reads the file and goes through the variables. Where `mine` equals `base` it takes what the file has. Where the file equals `base` it writes `mine`. Where both changed differently, the file wins. A missing variable counts as a value like any other. The file is one plain table without times.

```mermaid
flowchart TB
  S[Save under the lock] --> A{Did this session change it?}
  A -->|no| T[Take what the file has]
  A -->|yes| B{Does the file still have what this session saw?}
  B -->|yes| M[Write this session's value]
  B -->|no| F[The file wins]
```

The diagram is illustrative.

**Axis:** Who is right when several sessions write

**Basis:** Quoted from `crates/gamebar/src/vars_store.rs`: "The file as it was last read or written." The base is already kept there, beside the times and the pending edits. Prior art: the three-way merge of version control. Argument: a small model of one variable, two sessions and a person editing the file was walked through completely, 3 042 states in up to seven steps. Once writing stops, all sessions agree as soon as each has saved once more after the last save that changed the file. A conflict arises in the same 408 steps whichever rule decides it. Either way the session that saves sees the conflict. If the file wins, that session is also the one that loses its change, so it can say so. If the later save wins, it writes over a value (252 steps) or a removal (156 steps) of somebody else, who may never learn of it. The model leaves out limits, defaults, failed writes, unreadable files and a full memory.

**Rationale:** A removal is a variable that `base` has and `mine` lacks, so nothing has to remember it afterwards. Unsaved changes are the difference of two bounded documents, so nothing piles up, however long the disk refuses. No clock takes part. An edit by hand is an ordinary change of the file.

**Downsides:** Several guarantees become weaker, and the owner should accept them knowingly:

- SCR-10 says "each with its change time so the newest change wins". Here a session loses what it did to a variable since it last saw the file, normally up to ten seconds, and longer when it could not save.
- Two sessions that both keep changing one variable do not take turns: the one whose save always comes second loses every time. The unit is the variable, so two sessions that change different fields of one table are in conflict too.
- What changed and changed back between two looks is not seen. If another session created and removed a variable in that time, a value this session created meanwhile is still written.
- A variable that only this session has, and has not saved, is written even after its file was deleted by hand.
- Two sessions can each fit the limit and not fit together. The later one then saves nothing, small unrelated changes included, until the merged document fits again, and what it changed is lost if it ends before that.
- A person who saves the file in the instant between the bar's read and its write loses the edit, as today.

**Complexity:** Medium. The rule is small. The cases around it have to be written down: manifest defaults are not stored values, a file that cannot be read is not an empty one, and `base` may move on only when both the file and the script have the new value.

### 2. `vars` is read-only and a call changes it

**Description:** `vars` stays an ordinary table that `pairs` and `#` understand, but it is read-only at every depth. A script changes a variable by a call, `save("best", 42)`, or several at once with a table of them. The bar reads the argument, judges type and limits against its own document, and either takes the change and shows it in `vars` at once or raises an error at that line. The document that counts lies with the bar and always fits the limits; the script only sees a copy of it.

**Axis:** How the bar learns what the script wrote

**Basis:** Quoted from `crates/gamebar-core/src/lua/vars.rs`: "a variable that cannot be kept gets its last value back". That repair is needed only because a script can write what cannot be kept. Prior art: Roblox and the web's local storage take a changed value by a call and refuse it there. In WezTerm's shared table, writes into nested tables did nothing and said nothing until 2023; a read-only table makes the same mistake an error.

**Rationale:** The comparison after each run and the copy it needs go, nothing refused has to be put back, and a frame without a call costs nothing. A swap is one call and one verdict. A stored value and a manifest default cannot be mixed up, since only a call stores. A refused value never appears anywhere, so it cannot be taken for a removal. A variable that is too large is refused alone and does not stop the session's other variables, unlike in idea 3; only two sessions that do not fit together still do, as idea 1 says. After a memory error the new Luau state starts with the bar's document, so no accepted change is lost.

**Downsides:** SCR-10 calls `vars` "one global table `vars` for reading and writing"; writing moves into a call. Authors lose `vars.count += 1` and `table.insert(vars.list, x)`, which the plan names as a test of the feature, and have to clone a stored table before they change it. An uncaught refusal fails the surface it happens in, unless the call returns the reason instead. Reading the argument still needs the limits on bytes, entries and depth, and a limit on time, since a table can have room for far more entries than it has. Every accepted value exists twice, in the bar and as a read-only copy in the script's memory, and making that copy can fail when the memory is full, in a call as well as when others' changes arrive. Starting the Luau state again from the document covers that, but the surface that was running fails and what the script kept outside `vars` is gone. A reference taken before a call still shows the old table. Several changes in one call are accepted together, but idea 1 merges each variable for itself, so a conflict with another session can keep half of them; what belongs together has to be one variable.

**Complexity:** Medium. Fewer rules than idea 3, but the call, the copy and a full memory have to be settled together.

### 3. Judge the whole at the save

**Description:** `vars` stays a table that scripts write into. Nothing looks at it while frames run. Every ten seconds, and at the end, the bar reads the whole table once and stops at the first byte, entry or level over the limit. If it stopped, nothing is saved, one notice names the reason, and the script goes on with what it has. A later save judges again.

**Axis:** What a limit protects, and what happens at it

**Basis:** Quoted from `crates/gamebar-core/src/lua/vars.rs`: "After each reading the table holds exactly what is kept". That promise is what needs a verdict on each value, an order among them and room to put values back. Argument: whether the whole is over a limit does not depend on the order in which it is read.

**Rationale:** The special cases for order, growth, shares and swaps have no reason left, and authors keep the table they would expect.

**Downsides:** SCR-10 says "A write over a limit is not kept: a notice shows and the previous value stays"; here it stays in the script and nothing at all is saved. As long as that lasts, the session cannot compare its variables either, so it takes nothing from others, `/game-bar skin set` included, and what it changed is lost when the Luau state or the process ends, however long ago that was. Notices come up to ten seconds after the mistake. Each kind of value that is no data needs a rule of its own: a function in place of a stored number must not count as a removal. References that a script holds to a stored table go stale when another session changes it. The time limit on reading stays.

**Complexity:** Medium

### 4. Settings apart from state

**Description:** Declared parameters live in a file of their own that only a person and `/game-bar skin set` write. Scripts read them. What a script remembers lives in a second file that only the bar writes and nobody is invited to edit.

**Axis:** What lies on disk

**Basis:** Quoted from the specification: "a Luau table literal written by the bar, editable by hand". Prior art: Visual Studio Code's `settings.json` beside its global state, and the separate state directory of the XDG base directories.

**Rationale:** What a person typed can no longer be lost to a script or to a script's oversized data, and a mistake in the settings file costs no state.

**Downsides:** It changes two sentences of SCR-10: that a script may write a declared key, and that there is one file. A skin with a switch inside the bar has to keep it in state, where the command does not reach it. The command and an editor can still overwrite each other. A key that becomes a parameter in a later version has to change files. Conflicts between the scripts of several sessions still need idea 1.

**Complexity:** Medium

### 5. Settings only in the first release

**Description:** In 4.0 `vars` holds the declared parameters and scripts only read them. `/game-bar skin set` is the only writer besides the person. What scripts remember comes later as a feature of its own, designed for the first skin that needs it.

**Axis:** How the bar learns what the script wrote

**Basis:** Argument: the first release ships a minimal and a test skin, and the specification names no value that one of them must remember. Adding a way to write later is a compatible change, while changing how writes merge after a release is not.

**Rationale:** Reading scripts' tables, merging sessions and pending changes go. What stays is reading a file within limits, one command that writes under the lock, and showing changed settings to running scripts.

**Downsides:** It drops the sentence "Undeclared keys are free script state" from the first milestone. A game bar is a natural place for records and counters, so the need is likely to come soon.

**Complexity:** Low

### 6. Counters and records merge by meaning

**Description:** A declared variable may say how two sessions' changes combine: as a sum, as the larger or as the smaller. For a sum the save writes the file's value plus what this session added since `base`.

**Axis:** Who is right when several sessions write

**Basis:** Prior art: Neovim merges histories, registers and marks in one file by different rules. Argument: when two sessions both count from ten to eleven, the result is eleven under the present rule and ten or eleven, never twelve, under any rule that picks one side.

**Rationale:** Counters and best scores are what a game bar would keep, and no rule about who comes first gets them right.

**Downsides:** Resets go wrong: two sessions that both set ten back to zero end at minus ten, and a best score lowered by hand comes back from another session. Removal, a failed save and very large numbers need rules too. An addition such as `add("wins", 1)`, which the bar keeps as an amount, avoids the first of these and suits idea 2 better than a rule in the manifest. No skin needs it yet, and it can be added later.

**Complexity:** Medium

## Decision

The owner chose idea 3 on 2026-12-23, changed so that a change which cannot be kept is only not saved and holds up nothing else. Idea 1 says how sessions share: what is already in the file wins a conflict. Changes are saved within a second and the other sessions look at the file once a second. The rules are in `docs/ideation/2026-12-23-skin-variables-cases.md`.

## Rejection Summary

| # | Idea | Reason Rejected |
|---|------|-----------------|
| 1 | Save only if the whole file is unchanged | Little simpler than idea 1, and sessions that change different variables lose each other's work |
| 2 | As idea 1, but the later save wins a conflict | Nearer to today's wording, but edits by hand and removals are overwritten and whoever made them may never learn of it |
| 3 | Hand operations to a writer thread that applies them in order | An operation that waited for the disk overwrites newer values, and the queue needs a limit; the thread may still carry idea 1's file access |
| 4 | Write through to the file at each assignment | A lock and a disk write inside a frame's budget, for each frame of a careless skin |
| 5 | Update functions run on the stored value under the lock | A skin's code would run while other sessions wait for the lock |
| 6 | One session holds a lock and is the only one that saves | Skins behave differently from window to window for no visible reason, and what the others count is lost |
| 7 | One file for each session | A new session has to choose whose state it inherits, and the rest is lost |
| 8 | Write what this session changed, take over nothing while running | Overwrites unseen changes, and two bars of one skin drift apart until they restart |
| 9 | One file for each variable | Names need encoding for Windows, no change covers two variables, and the limit on the whole needs a lock again |
| 10 | A log of assignments that is compacted | Late lines still bring old values back unless idea 1 checks them, and compaction is one more mechanism |
| 11 | Two fixed blocks written in turn | Guards against a full disk and a broken write, which are not where the defects were, and nobody can edit the file |
| 12 | Only declared variables | Takes variables whose names are not known beforehand; idea 1 removes the main reason for it |
| 13 | Only single values, no tables | Takes lists from authors, although reading them within limits is solved |
| 14 | No limit besides the script's memory | The file must be read again, and a skin's user bears its size |
| 15 | A table may stand in one place only | Unnecessary once reading stops at the limit |
| 16 | Start the skin again when a variable is refused | A visible restart for a mistake that an error covers |
| 17 | Save only at the end | A crash or a killed process loses everything |
| 18 | A command that opens the file for editing and checks it | Useful beside idea 4, but it adds to the feature instead of simplifying it |
| 19 | `vars` as a proxy that checks each assignment | `pairs` finds nothing in it, and tables inside it still change unseen unless they are read-only; idea 2 gets the same gain with a plain table |
| 20 | A plain table whose stored tables become read-only | The bar sees an assignment only after the script ran, so the error comes late or not at all |
| 21 | Measure the table before copying it | Keeps every mechanism and adds a cleverer reader |
| 22 | Keep a full history of operations | Grows for ever to keep a promise that a status bar does not need |
| 23 | Keep a second copy of the file on a conflict | Gives the user files to reconcile by hand |
