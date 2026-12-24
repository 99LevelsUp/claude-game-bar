# Measurements before the skin platform

Questions the skin platform depends on, measured in December 2026 with throwaway probes that are not
part of this repository. "Observed" means the behaviour was seen on Claude Code 2.1.355 on Windows
11; "types say" means it is read from the mod declarations that version ships and was not seen
running. A question without an answer names the fallback the platform is built on until there is one.

## Surfaces

| Question | Answer | Evidence |
|---|---|---|
| Does a mod learn the terminal's background colour? | No. `$.theme.get` is undefined at run time. The background counts as unknown on every surface. | observed |
| Which surfaces accept a `Button`? | The band above the prompt and a pane. The status line, the area beside the prompt and the underlay refuse a tree that holds one. | observed in the plugin test kit |
| Do clicks on those buttons reach the mod? | Not measured. Fallback: no clicks in 4.0.0. | open, needs a person at a terminal |
| What is a blank cell, through which the underlay shows? | A cell without a background that holds nothing or a space; a space on the default background is unpainted, in a `Raster` too. Fallback until seen: a space with the default background. | types say |
| Does a surface know its position on the screen? | No. The props carry sizes only. | types say |
| How many rows does the status line get? | At most 5 (`maxRows`). | types say |

## Installation and the mod

| Question | Answer | Evidence |
|---|---|---|
| Can an installer set the plugin's option without the user? | Yes. `claude plugin install <plugin>@<marketplace> --config <key>=<value> --json` exits 0 with `configApplied: true`, and the mod reads the value, one with a space included. `claude plugin configure <id> --values-stdin --json` changes it later. | observed, sandboxed configuration |
| Do the mod's tests run without a terminal? | Yes. `claude plugin test mod` with no stdin and piped output: exit 0, 61 tests in 3.5 s. | observed |
| Does a slash command make a round trip through a child process? | Yes, its arguments and the reply text arrive. Starting the child took 100 ms, one question and answer 29 ms. | observed |
| Can the mod read and hash a 10 MiB binary? | Only in parts: one read is limited to 4 MiB. In 2 MiB ranges the read took 250 ms and SHA-256 13 ms, and the digest matched. | observed |
| Can the mod verify an Ed25519 signature? | No. `crypto.subtle` has only `digest`. The mod checks the SHA-256 alone. | observed |

## Luau

mlua with vendored Luau, a release build. Median and 99th percentile, in microseconds; on the
Raspberry Pi the middle one of three runs.

| Measurement | Windows x64 | Linux x64 (WSL) | Linux arm64 (Raspberry Pi 5) |
|---|---:|---:|---:|
| State, prelude, sandbox and a small skin | 778 / 911 | 686 / 1 075 | 527 / 638 |
| Compile and run 20 100 lines (507 KiB) | 85 588 / 98 085 | 75 827 / 84 336 | 76 704 / 77 523 |
| Empty call | 0.10 / 0.20 | 0.09 / 0.12 | 0.57 / 0.57 |
| Build a tree of 200 elements | 150 / 265 | 94 / 184 | 310 / 351 |
| Build a tree of 500 elements | 394 / 647 | 261 / 623 | 798 / 856 |
| Resume one coroutine | 0.20 / 0.60 | 0.15 / 0.40 | 0.87 / 1.04 |
| 50 resumes that write 20 properties | 14.6 / 42.9 | 9.5 / 38.9 | 35.1 / 37.7 |
| Compare 500 elements, safe mlua calls | 404 / 799 | 281 / 556 | 428 / 448 |
| Compare 500 elements, raw Luau C API | 113 / 256 | 79 / 181 | 122 / 127 |
| Compare 500 elements, in Luau | 637 / 1 089 | 394 / 779 | 2 119 / 2 223 |
| A write, then `measured` of the root in the same resume | 106 / 208 | 75 / 150 | 123 / 126 |

`measured` sees the write made before it in the same resume.

**Elements as plain tables.** The bar compares the live tree once per frame, and may spend 1 ms on
500 elements with 20 changed properties on the Raspberry Pi. It takes 0.12 ms there through the raw
C API, and the slowest of 6 000 comparisons took 0.53 ms. So elements are plain tables, and userdata
is not needed. The safe mlua calls hold the limit too, at 0.43 ms and 0.59 ms at most; a comparison
written in Luau does not. The runs kept the processor busy at its full 2.4 GHz. A bar mostly waits,
and at the idle clock of 1.5 GHz the same work should take up to 1.6 times as long, which was not
measured.

**Script budgets.** The planned values hold on all three machines: 200 ms to load a skin, 20 ms for
a surface function, 5 ms for a resume, 20 ms for a click, 50 ms to sample a scale, 30 ms for all
scripts of a frame, 256 coroutines and 32 MiB per skin. A skin of 507 KiB, far larger than any
planned, loads in under half of its budget.

### How far the interrupt reaches

Each script ran under a 20 ms deadline and the 32 MiB cap. The numbers say how long after the
deadline it returned.

| Script | Windows x64 | Linux x64 (WSL) | Linux arm64 (Raspberry Pi 5) |
|---|---:|---:|---:|
| `while` loop, `pcall` around a loop, loop in a coroutine | 0.1 ms | up to 3.3 ms | 0.1 ms |
| `string.find` and `string.gsub` with patterns | 0 ms | 0 ms | 0.1 ms |
| `table.sort` with a Luau comparator | 0 ms | 0 ms | 0 ms |
| `table.insert` at the front, `buffer.fill`, in a loop | 1.9 ms | 2.1 ms | 0.8 ms |
| `string.rep` and concatenation in a loop | ends at the memory cap | 6.2 ms | 3.7 ms |
| `string.upper` of 12 MB | 11 ms | 13 ms | 17 ms |
| `string.split` of 1 MB of commas | 34 ms | 21 ms | 19 ms |
| A host function that takes 50 ms | 31 ms | 30 ms | 30 ms |
| `table.concat` of 1 M numbers | 81 ms | 77 ms | 93 ms |
| `table.sort` of 60 000 long strings | 23 ms | 129 ms | 202 ms |
| `table.sort` of 1 M numbers | 121 ms | 100 ms | 136 ms |
| Plain `string.find` in 12 MB, short needle | 100 ms | 129 ms | 326 ms |
| Plain `string.find` in 12 MB, 1 KB needle | 217 ms | 4 141 ms | 10 118 ms |
| Plain `string.find` in 12 MB, 4 KB needle | 841 ms | 16 763 ms | 40 121 ms |

`utf8.len`, `table.find`, `table.move`, `table.create`, `table.clone` and a single `buffer.fill` on
the largest inputs the memory cap allows finished within the deadline, but for `utf8.len` on the
Raspberry Pi, which ran 2 ms past it.

**What the interrupt cannot stop.** Among the builtins only the pattern matcher and a comparator
written in Luau give the interrupt a chance to run. These run to their end whatever the deadline
says: `string.find` with `plain`, `string.rep`, `string.upper`, `string.lower`, `string.reverse`,
`string.split`, `utf8.len`, `table.sort` without a comparator, `table.concat`, `table.insert`,
`table.remove`, `table.find`, `table.move`, `table.create`, `table.clone`, `buffer.fill`,
`buffer.copy`, and every host function. The memory cap bounds all but one of them to a fraction of a
second. The exception is a plain `string.find` with a long needle, whose time grows with the product
of both lengths: it can hold the render thread for many seconds. An overrun is counted when the call
returns, and a render that does not return is ended by the mod, which restarts a stuck process.
