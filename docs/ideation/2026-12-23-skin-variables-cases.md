---
date: 2026-12-23
topic: skin-variables-cases
mode: repo-grounded
---

# Cases the requirements for a skin's variables must settle

The reviews of `docs/ideation/2026-12-23-skin-variables-ideation.md` named these cases. The idea numbers are those of that document.

## Decided

Owner's decision, 2026-12-23: scripts write into the table (idea 3), because that is natural in Lua. Idea 3 changes in these points, which remove its main downsides:

- **A change that cannot be kept stays in the script and is only not saved.** The file keeps the value it had, a notice names the variable, and the next save judges again from the beginning. Nothing is put back into the script's table for a refusal.
- When the merged document is over a limit, the changes of this session that grew most are left out one after another until it fits. The rest is saved. What did not grow is never left out, so in the worst case the file stays as large as it was.
- One rule holds for every reason: too large, too deep, a table that holds itself, the wrong type, or something in it that is no data. The variable is not saved as a whole. Only `nil` removes a variable.
- A session with such a change goes on taking over what others changed.
- The table is read at most once a second, and only when a script ran, so a notice comes soon and the bar has a recent copy after a memory error.
- A table that others changed is filled in place, so that a script's reference to it stays good. One that stands in several places is replaced.

**What is already in the file wins a conflict** (owner's decision, 2026-12-23, over the later save winning and over the newest change by time). It is the same for edits by hand and for `/game-bar skin set`, which are ordinary changes of the file.

**Changes spread within about two seconds** (owner's decision, 2026-12-23, over a save every ten seconds with a look at the file only then). A change is saved within a second. Every session looks once a second whether the file changed and takes over what is new. A skin that changes its variables all the time is saved at most once in ten seconds; a session keeps up to ten saves in reserve before that, so that a few changes in a row, such as clicks, are not held up. The owner expected a saved variable to reach the other sessions like an event; without a server between the sessions the file takes that part. It also makes conflicts rare for single changes such as clicks, since two sessions now have to change one variable within about two seconds. It does not for a script that writes the same variable whenever it runs: every session runs that script, and most of what the sessions write is lost to each other.

A simulation of one hour showed both. Eight clicks three seconds apart reached all four sessions within 1.9 seconds; with a plain pause of ten seconds between saves about half of them never did. When every run writes, a session saved 369 times in the hour, and eight sessions drew again because of others up to 2 583 times each, about every 1.4 seconds. So the reserve bounds the traffic, and a notice for each lost change is out of the question.

What this does not give: a notice has no line number, a script sees a value that will be gone after a restart, and about a second of changes is lost with a memory error.

Checked with a model of two sessions and two variables, all 1 048 576 combinations of the file, both bases and both tables: the bar never makes the file outgrow the larger of the limit and its earlier size, nothing is left out that would fit, and the state settles. 200 000 random documents with two limits kept the limit too, whatever the order of their keys. The model used the rule that the file wins a conflict. It leaves out defaults, failed writes, unreadable files and wrong types. A reading took 2 µs for a few variables, 0.6 ms for 1 500 entries and 5 ms at the limit on a desktop computer; the Raspberry Pi was not measured.

This changes SCR-10 of the specification: "the previous value stays" holds for the file and no longer for the script; a function inside a table keeps the whole variable from being saved, where it is only left out today; the change times and "the newest change wins" go; and saving every ten seconds becomes saving within a second.

The cost of looking at the file once a second was not measured on the Raspberry Pi.

## Whichever way scripts write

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

## If a call changes `vars` (idea 2, not chosen)

- The call's name and form, for one variable, for several at once and for removing one, since a table cannot hold `nil`.
- Whether a refusal raises an error, returns the reason or both, and what becomes of earlier calls when the surface fails later.
- What functions, cycles, shared tables, metatables, sparse tables and numbers that are not finite become: the whole call is refused, or a part is left out.
- When a change counts if the copy for the script cannot be made, also when the script catches the error.
- How the time and the number of calls are limited, refused ones included.
- What a script sees that calls while it goes through `vars`. A test with Luau showed that adding variables there can go on until the time limit ends it.
- `vars` has to be named to the compiler as a global that changes. The same test showed that a script otherwise goes on seeing the value from before the call.

## If scripts write into the table (idea 3, chosen)

- What happens when there is too much to read, or reading takes too long, so that not every variable was judged.
- How often the notice of a change that is still not saved shows again.
- What happens when a script replaces the whole table with `vars = {}`.
