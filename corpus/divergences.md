# Corpus divergences

The cases of this corpus that the Rust core does not draw byte for byte as 3.x recorded them, each
with its reason. The corpus replay (`crates/gamebar-core/tests/corpus.rs`) reads one case per line
of the form

    - `case-name`: reason

and fails when an excused case matches again, so this list never outlives the difference it names.

A case may be excused only for an intentional difference:

- 4.0 does not read names from before 1.0.0 (`DOOMBAR_*`, `MUGSHOT_STATE`, `mugshot_*` files,
  `[legacy]` aliases, `GAMEBAR_PRESET`), so a case whose 3.x output depended on one of them
  differs by design;
- the text of a TOML parse error after 3.x's `does not parse: ` prefix comes from the parser and
  may differ.

Any other difference is a defect of the port and is fixed, not excused. No recorded file is ever
edited to make a case pass.

## Excused cases

None: every case matches.
