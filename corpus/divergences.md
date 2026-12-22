# Corpus divergences

The cases of this corpus that the Rust core does not draw byte for byte as 3.x recorded them, each
with its reason. The corpus replay (`crates/gamebar-core/tests/corpus.rs`) reads one case per line
of the form

    - `case-name`: reason

and fails when an excused case matches again, so this list never outlives the difference it names.

A case may be excused only for an intentional difference:

- 4.0 does not read names from before 1.0.0 (`DOOMBAR_*`, `MUGSHOT_STATE`, `mugshot_*` files,
  `GAMEBAR_PRESET`), so a case whose 3.x output depended on one of them differs by design;
- the text of a TOML parse error after 3.x's `does not parse: ` prefix comes from the parser and
  may differ;
- 4.0 has no token-savings values, so a case that draws one differs by design.

Any other difference is a defect of the port and is fixed, not excused. No recorded file is ever
edited to make a case pass, with two exceptions, and nothing else in the cases changed:

- when the bundled games moved from `src/games/` to `games/` (19.12.2026), the games path in the
  recorded script state keys of 63 cases was rewritten to the new folder;
- when 4.0 stopped making a read or keeping a state file altogether, its recording was removed from
  the cases that had it (from 22.12.2026): the read of the saved theme (`theme`), and the
  token-savings reads (`savings.leanctx`, `savings.lingua`) with their accumulator file
  (`savings_<session>.json`), and the question whether to keep a rate-health file that is not
  there (`ratehealth.unread`).

## Excused cases

- `savings-doom-200-counted`: draws the tokens saved, a value 4.0 does not have
- `savings-doom-200-first`: draws the tokens saved, a value 4.0 does not have

## Changed state files

What 3.x kept in two account-wide rate files, the pool (the file `GAMEBAR_RATELIMITS` names in
every case) and the rate-health accumulator (`gamebar_ratehealth_<key>.json`), 4.0 keeps as the
`pool` and `health` parts of one file, shaped `{ "v": 1, "pool": ..., "health": ... }`, so that one
cross-process lock covers both. 4.0 does not read 3.x's files. The replay puts the two recorded
files into that one before the render and reads each back from its part after it (`CaseHost` in
`crates/gamebar-core/src/replay.rs`), so every case still compares both byte for byte, with the
outside reads in 3.x's order; no case is excused for it.

## Intentional limits

Input that 3.x accepted, or failed on in its own way, which the Rust core refuses or reads
differently on purpose: one resident process draws every session, so input from a skin, a game
package, an image or a transcript must never crash it. No corpus case reaches any of these.

- Expression depth: an expression may nest parentheses, cases, function calls and "in (...)" lists
  64 levels deep and hold 1000 operators on the longest path of its tree; past that the skin file
  fails with 3.x's "Maximum call stack size exceeded". 3.x had no fixed limit and threw the same
  error only where its stack ran out (about 700 levels of parentheses; a 2000-long unary chain
  still loaded). A stack overflow in Rust aborts the process, so the limits sit where the Rust
  core's own stack is safe (see `crates/gamebar-core/src/skin/expr.rs`).
- Variable chains: a variable is evaluated inside the expression that reads it, so a chain of
  variables stacks evaluations. The expressions a render is evaluating at once may hold a fixed
  budget of stack, which allows 136 plain links (`a = "= $b"`, `b = "= $c"`, ...) or one
  variable 1000 operators tall inside another short one; a variable read past it is null, so the
  parameter keeps its default. A variable whose value is a list or a table is evaluated level by
  level within the same budget: one value nests 364 levels before a level past the budget is null,
  and a chain of links that are each a deeply nested table runs out sooner (four links of 74
  levels). A value that arrives whole, a variable's value already evaluated earlier in the render
  or a metric's value, counts its levels where it is placed into another, so no variable's value
  nests deeper than 364 levels however it is put together, in whatever order the skin reads it
  (variables that each wrap the one before in 78 levels read whole up to 312 levels, and past
  that a level beyond the budget is null). 3.x read any chain its stack allowed and failed the
  render with "Maximum call stack size
  exceeded" past that. A variable read past the budget is not kept for the render, because the
  same variable read from shallower down reads through; read again from the same depth before the
  render keeps another value, it gives the value it gave there before, without being evaluated
  again, so a chain whose links each read
  the next twice (`a1 = "= $a2 + $a2"`) takes as many evaluations as it has links, not 2^n. 3.x
  kept every value and evaluated such a chain once per link up to its stack.
- Tree depth: a skin entry may nest its nodes 48 deep (the most nodes on a path from its root
  down, however they are placed: by reference, inline, by a repeat or as a switch case); a deeper
  tree fails the skin file with 3.x's "Maximum call stack size exceeded", so the default skin is
  drawn. 3.x had no fixed limit and failed the file the same way where its stack ran out (a chain
  of about 600 to 870 references, depending on the containers). Building, resolving, fitting,
  drawing and dropping a tree each recurse once per level, so the limit sits where the Rust core's
  own stack is safe (see `MAX_DEPTH` in `crates/gamebar-core/src/skin/load.rs`). The bundled skins
  nest 6 deep.
- Built bytes: building a skin file's entries may copy at most 16 MiB, counting each placement's
  path and id with its element's table and each repeat copy's template as its item fills it
  (measured before the copy is made). Past that the entry being built and every later entry of the
  file are skipped with a `too-many-nodes` warning (`skin "<name>" builds more than 16 MiB of
  nodes; skipped`; an entry that passed the 20,000-node cap first keeps that cap's warning), and
  the build stops at once: the rest of that entry and the later entries are not read, so the
  warnings they would have given are not given. 3.x shared an element's table between
  its placements and had no such limit; the Rust core copies the table into every placement, so
  long ids or a large table placed many times stayed under the 20,000-node cap and still copied
  gigabytes (see `MAX_BUILT_BYTES` in `crates/gamebar-core/src/skin/load.rs`). The bundled skin
  files copy at most about 0.1 MB.
- Placed size: no node may be placed wider than 65,536 columns, taller than 1,024 rows or larger
  than 1,048,576 cells, and the placed nodes of one render may not cover more than 4,194,304 cells
  together (a layer holds a cell for each of its positions while its children draw, so nested
  layers that each pass could still take gigabytes); a fit past either fails the render with 3.x's
  "Invalid string length", so the default skin is drawn. A mirrored anchor's side column, a grid's
  cells and a child placed wider than its parent can double a size at every level, so a tree
  within the depth limit could be placed 2^47 columns wide. 3.x placed the same sizes and failed
  the render with that message when a line outgrew V8's longest string (or ran out of heap on too
  many rows or layers); the Rust core would spend minutes and gigabytes drawing such lines first.
  A skin that is linear but absurd, such as 66 labels each 1,000 columns wide in one row, now
  fails where 3.x drew it cut to the terminal (see `MAX_PLACED_COLUMNS` in
  `crates/gamebar-core/src/layout/fit.rs`). The bundled skins stay far below the caps at every
  width.
- Built values: the expressions of one render may build at most 16 MiB, counting the text each
  concatenation adds and every copy of a variable's or a metric's value read, each value at 32
  bytes on top of its text and keys; past that what would be built is null and the render fails
  with 3.x's "Invalid string length", so the default skin is drawn. Variables that each double the
  next (`a = "= $b || $b"`, or `a = ["$b", "$b"]`) stay within the stack budget while the value
  grows without bound: about 35 links ask for 2^35 bytes, and the Rust core would abort when that
  allocation failed. 3.x failed the text with that message when it outgrew V8's longest string,
  but shared a variable's list by reference and drew a list of 2^30 numbers, which now fails once
  its copies pass the 16 MiB, because the Rust core copies a kept value where it is read (see
  `MAX_BUILT_VALUE_BYTES` in `crates/gamebar-core/src/skin/expr.rs`). The bundled skins build at
  most 2.4 KB in a render. A conversation library's expressions are metered each on its own the
  same way, its facts read as copies, and one past the meter fails the library call.
- TOML nesting: the TOML parser reads inline tables and arrays at most 80 levels deep, and a table
  header or a dotted key at most 80 keys long, so a skin file or a game manifest past either does
  not parse (its error names the recursion limit). The three add up: a value under a long header
  and a long dotted key can still nest about 230 levels. 3.x's parser read inline tables and
  arrays 1000 levels deep (an inline list of lists 500 lists deep) and headers and dotted keys
  with no limit of its own.
- JSON depth: a JSON line (a transcript line, a journal line, a state or cache file) whose arrays
  and objects nest more than 256 levels deep is refused like a malformed line, so the reader
  skips it as it skips a torn line. V8's JSON.parse reads any depth; the Rust parser recurses
  once per level, and so do the clone, printing and drop of what it reads.
- Image size: an image, or the canvas a sprite's frames are drawn on, may be at most 4096 pixels
  on either side. A larger image, or a canvas taken from a frame's header that is larger, is
  unreadable, and its element draws its default. 3.x had no limit: it decoded such an image, or
  threw when an allocation failed, which failed the render and fell back to the default skin.
  Sizes come from a PNG's header and can be anything up to 2^32 - 1, and a failed allocation
  aborts the Rust process. A PNG's compressed data is inflated no further than the scanlines its
  header declares; 3.x inflated all of it and ignored the excess, so the drawn pixels are the same
  and only the checksum of the ignored part goes unchecked.
- Data forms: the skin programs run as data, not JavaScript. A data form over 256 KiB, or a
  conversation library over 500 conversations, 2,000 lines or 64 `[let]` values, fails to load
  like one that does not parse, and a library `[let]` value or line that builds a text over 1 KiB
  fails its call (a fact passed on as it is and a condition's value are not held to it, so a
  long fact is still said as 3.x said it). 3.x ran the JavaScript under a vm timeout and a 64 MB
  worker heap, which stopped such programs in their own way; the bundled forms are far below
  every limit (see `CONTRIBUTING.md`).
- Sort order of odd tasks and subagents: a task whose status is none of completed, deleted,
  in_progress and pending is listed after all the known ones, and a task or subagent without a
  time counts as starting at 0. 3.x's comparators gave NaN for these, which makes the order the
  JavaScript engine's own; Rust's sort needs a consistent order and may panic without one. Known
  statuses with times sort exactly as in 3.x.
