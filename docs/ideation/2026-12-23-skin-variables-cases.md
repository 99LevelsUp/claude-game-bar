---
date: 2026-12-23
topic: skin-variables-cases
mode: repo-grounded
---

# Cases the requirements for a skin's variables must settle

The reviews of `docs/ideation/2026-12-23-skin-variables-ideation.md` named these cases. The idea numbers are those of that document.

## Whichever way scripts write

- Who wins when a session and the file both changed a variable, and whether edits by hand and `/game-bar skin set` differ from what scripts write.
- Whether a session that always saves second may lose every time, and what authors are told about it.
- Whether the session that loses a change shows a notice, and how often.
- That merging goes by top-level variable, also for changes made together.
- That a variable created and removed by others between two looks can come back.
- What a missing file means: everything removed at once, or only when it is still missing at the next look. What happens to variables that only a session has.
- What a session without a readable base does: the file is invalid at the start or during the run, cannot be opened, or is repaired later. An invalid file is never overwritten.
- What `base` and `mine` become after a lock that was not had, a failed write, and a written file whose values did not get into the script's memory.
- What happens when a merged document is over the limit: the notice, what is still taken from others, the way out, and the end of the process.
- How manifest defaults stay apart from stored values, what removing a parameter shows the script, and what storing the default value means.
- What happens when a new version of a skin changes a parameter's type or default, or declares a key that was free, and when an edit by hand breaks the declared type.
- Which bytes, entries and levels count towards the limits, and how equality is judged for numbers and tables.
- What `/game-bar skin forget` does while sessions run.
- Which part of a save runs on the thread that draws, when surfaces draw again after others' changes arrive, and how much a save near the limit may cost on the Raspberry Pi.
- Whether a save that changes nothing leaves the file, its comments and its layout alone.

## If a call changes `vars` (idea 2)

- The call's name and form, for one variable, for several at once and for removing one, since a table cannot hold `nil`.
- Whether a refusal raises an error, returns the reason or both, and what becomes of earlier calls when the surface fails later.
- What functions, cycles, shared tables, metatables, sparse tables and numbers that are not finite become: the whole call is refused, or a part is left out.
- When a change counts if the copy for the script cannot be made, also when the script catches the error.
- How the time and the number of calls are limited, refused ones included.
- What a script sees that calls while it goes through `vars`. A test with Luau showed that adding variables there can go on until the time limit ends it.
- `vars` has to be named to the compiler as a global that changes. The same test showed that a script otherwise goes on seeing the value from before the call.

## If scripts write into the table (idea 3)

- What counts for the comparison in place of a value that is no data or has the wrong type; it must not count as a removal.
- Whether the script's table is corrected afterwards.
- Whether settings still arrive from others while the script's table is over the limit.
- Which document a new Luau state starts with after a memory error, and how old it may be.
- What becomes of references to a stored table when another session changes it.
