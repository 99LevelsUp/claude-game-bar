# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [4.0.0] - 2027-01-01

The first release of version 4. It is a new program, which the entry of 4.0.0-beta.1 describes; below
is what changed since 4.0.0-beta.5.

### Added

- The settings window opens with a tab `Skins`: the skins you have and those that can be downloaded,
  with small previews. A press chooses one, and only then is it downloaded. The skins of this
  repository are always in the list. `[x]`, or `/game-bar skin delete <skin>`, deletes a downloaded
  skin that is not chosen.
- A `graph` has a `base`: bars and an area are filled from that number, up to the larger ones and down
  to the smaller ones, not from the bottom.

### Changed

- The settings window is titled `GameBar`, and its tabs look like those of Claude Code's own windows:
  the tab that is shown is inverted, the one under the pointer is inverted in grey. The tab `Skin` is
  now called `Settings`; the command stays `/game-bar settings skin`.
- The samples in the tab `Glyphs` have a space after each glyph, as many terminals draw some of them
  wider than a cell and so over one another. The sets are sorted: first the plain ones for pictures,
  then the finer ones, and last the signs and emoji. The numbers in filled circles, `❶` to `➓`, belong
  to `enclosed` with the others, no longer to `dingbat`.
- The skin `minimal` is one line at every size, with `🧠`, `🕔` and `📅` for the context and the two
  limits and a moon for the effort level. A limit has its reset beside the bar in place of the
  percentage. Where there is little room
  the skin shows those three alone; the model and the folder come with the width.
- Skin `minecraft` 1.0.1: the experience is a thin line, as in the game, with the level in its middle.
- Skin `doom` 1.2.2: nothing lies behind the face, where there was a black box.
- The effort level is shown from the start of a new session, before its first prompt: that of the
  environment or the settings, or else the model's own. One given with `--effort` is known only from
  that prompt on.
- Days are written with two digits for the hours: `2d07h`, as `1h04m` has two for the minutes.

## [4.0.0-beta.5] - 2026-12-31

### Added

- The settings window has a tab `Skin` with what can be set in the skin that is drawn: switches for
  yes and no, fields for numbers and texts. It is there only when the skin has settings.
  `/game-bar settings skin <variable> <value>` does the same.
- Ten more glyph sets in the settings window: shapes such as `■◐⬢`, arrows such as `→⟶⭢`, and signs
  such as `★♚✔➤⏸①⅛`. Skins find them in `room.glyphs`.

### Changed

- The tabs of the settings window look like tabs: the one that is shown stands in a frame on a line
  across the window.

### Fixed

- The shapes and arrows of U+1F780–U+1F7DF and U+1F800–U+1F8FF count as one column wide, as terminals
  draw them. They were counted as two, which moved everything after them.

## [4.0.0-beta.4] - 2026-12-28

### Changed

- Every glyph set is on until you switch it off for a terminal in `/game-bar settings`. Before, only
  five were, and pictures stayed coarse until you had chosen the others. What was chosen in a beta
  is not taken over.

### Fixed

- The graph of tools in the skin `doom` 1.2.1 is empty for no tool, one dot high for one and two for
  two (a single one needs the glyph set `sixteenth`, see below). Up to four tools are exact, and sixteen or more fill its eight dots.
- A graph of octants draws a single dot beside an empty place as one dot where the glyph set
  `sixteenth` is on. It was always as high as two.

## [4.0.0-beta.3] - 2026-12-27

### Added

- Ten more glyph sets in the settings window, among them lines, diagonals, triangles, circles and
  the shapes of Powerline. Skins find them in `room.glyphs`.

### Changed

- The skin `doom` 1.2.0 stands in a new order: model, usage and project left of the face, activity,
  tasks, agents and system right of it. Panels are only as wide as they need, those without tasks or
  agents are left out, every processor has a column where there is room, and the graph of tools is
  two rows tall.
- A graph over a `background` draws nothing for its least number, so an idle graph is empty.

### Fixed

- The effort level and the advisor are known right after a start, and long tool output no longer
  makes them vanish.
- The skin `doom` shows the row of the context window also before the first answer, with an empty bar.

## [4.0.0-beta.2] - 2026-12-26

### Added

- `/game-bar settings` opens a settings window. In its tab Glyphs you check which glyph sets your
  terminal draws; with the finer ones the pictures of a skin are much sharper.

### Fixed

- The model has its name for people again, `Opus 5.6` and not `claude-opus-5-6`.
- The skin `doom` 1.1.0 shows the effort level and the permission mode as pictures again, and the
  tool activity in its blue. It no longer tells the size of the context window.
- What Claude Code prints during an install on Windows is readable.

## [4.0.0-beta.1] - 2026-12-25

Version 4.0 is a new program: a binary written in Rust, a mod for Claude Code and skins written in
Luau. Nothing of 3.x is taken over, neither its settings nor its skins.

### Added

- **One bar process per session**, held by the mod `game-bar`. There is no daemon, no hook and no
  statusLine command. The bar runs below normal priority and ends with its session.
- **Skins in Luau.** A skin is a folder with a manifest and a script that builds a tree of elements
  (`grid`, `text`, `bar`, `meter`, `graph`, `list`). The bar keeps the values fresh, lays the tree
  out and draws it, mostly without running the script. Scripts run in a sandbox with limits on
  time and memory, and one that fails says why while the rest draws on. `docs/skins.md` is the guide.
- **`/game-bar skin`** in the chat lists, chooses, updates and pins skins, sets their variables and
  says what a skin drew and how long it took.
- **Skin sources.** Any GitHub repository can offer skins. Packages are checked against their
  SHA-256, and a version never changes once it was seen.
- **Install scripts and signed releases.** `install.ps1` and `install.sh` need nothing but the
  system's own tools. The binary's manifest carries the owner's signature, and a plugin that was
  updated gets the binary of its version by itself.
- **The skins `doom` and `minecraft`**, rebuilt in Luau, are packages of their own that the bar
  downloads when they are chosen: `/game-bar skin use doom`, `/game-bar skin use minecraft`.
- **Images.** A skin can draw pictures and sprites from its package, scaled to the cells of the
  terminal.
- **Usage headroom**, the health of the DOOM face, learns the ratio of the two limits only from
  readings that belong together, so a reset of a limit no longer bends it.
- **Metrics measured on demand:** what no skin shows is not measured. New are the lines added and
  removed, the state of the branch's pull request and histories over time.

### Removed

- **claude-game-bar 3.x**, the Node.js and bash status line, with its command, its npm packages and its
  TOML skins. It is discontinued; its last release, 3.1.1, remains on npm. The DOOM and Minecraft
  skins are packages of 4.0 now, see above.

## [3.1.1] - 2026-11-25

### Changed

- **Minecraft: the first hotbar slot counts down to the 5h limit's reset** (⏳ `2h13m`) in place of
  the axe, which showed the context window's size (nearly always `1M`). A session without a 5h
  limit keeps the slot, empty.

### Fixed

- Display width: ⌚ ⌛ ⏰ ⏳ count as two columns, like the other emoji, so a cell holding one is
  not drawn a column too wide.

## [3.1.0] - 2026-11-24

### Fixed

- **A box without a border places its title by `title_align`** (#106). The title was always
  drawn at the start of the box; the DOOM panel titles are now centred, as their skin asks.
- **The offline bar keeps black black** (#103). Its greys now follow each colour's own
  brightness, dimmed by one factor (0.75), instead of squeezing every colour into the band 48 to
  168: the face's black background stays black, white becomes 191, and the bar still reads as
  switched off.
- **A skin of your own named like a bundled skin is no longer skipped silently** (#101). Such a
  folder (`skins/doom/`, `skins/default/`, `skins/minecraft/`) is still never drawn, but
  `claude-game-bar skin list` names it as not drawn, and a session that draws the bundled skin of
  that name shows a warning asking to rename the folder.
- **A missing or unreadable picture says so** (#98). A skin that names a file its folder (or its
  game's assets) does not have, a frame the skin's script names that the frames folder lacks, and
  a file that is no picture still draw the default, now with a warning naming the reference
  (`asset-not-found`, `asset-unreadable`), so a typo no longer looks like a working skin.
- **A skin whose references fan out can no longer stall the bar** (#97, #113). A skin entry
  builds at most 20000 nodes, every `switch` alternative included, and one render may draw at
  most 2000 of them (a switch counts its largest case; DOOM's tall bar builds 145). An entry past
  either cap is skipped with a warning (`too-many-nodes`, `too-large`) and the default game is
  drawn, instead of building a tree that grows with the power of its depth on the render daemon's
  one thread. A skin of many large alternatives, one drawn at a time, stays within the caps.
- **A switch's `when` reads its own room** (#95). `$width` and `$rows` in a case's condition were
  the terminal's room wherever the switch sat; they are now the room the switch was given (an
  anchor's side, a box's inside, a grid's cell), and a side its container does not bound keeps
  the container's. No bundled skin uses `when`, so no bundled bar changes.
- **A script the render had no time for keeps its last look** (#114). When a pass skips a
  script's call (its time ran out, a batch was cut short, the script host failed), the node now
  draws the script's last output, up to 5 seconds old, instead of its default for that one
  render. The DOOM mugshot's default is the healthy face, so a skipped call made a hurt face
  blink healthy.
- **The mugshot's learned health no longer resets when two sessions write it at once** (#56).
  The account's health accumulator is written atomically, and a file that is there but cannot be
  read or parsed at that moment (another session's write in flight) is left alone instead of
  being overwritten with sums starting from zero; one that stays broken for a minute is replaced.
- **The chat no longer jumps when a fact comes or goes** (#61). Every line of the conversations
  keeps its moment in the chat's cycle whether it applies or not; a line whose fact is not known
  leaves the message before it showing, so the chat no longer skips to another place in its
  cycle when, say, a subagent starts or the git status changes.
- **Detached reapers no longer pile up on Windows** (#53). A `node hook.js --reap` started by a
  render or the daemon was seen to hang for an hour and pile up with others. Its work now runs
  without blocking, and it ends itself after 20 s whatever a child process does; a healthy one
  still takes about 1 s.
- **One slow moment no longer freezes the mugshot for 30 s** (#94). A skin script that ran past
  its 20 ms budget was turned off for 30 s, and the DOOM face showed its default meanwhile; one
  stall of the machine was enough (a cold script measures about 3 ms on an idle PC). The first
  time in a row a script runs late, it is now turned off for 2 s, its node keeps the script's last
  output and no warning shows. Each further time in a row doubles the pause (4, 8, 16 s ... up to
  10 min) and the warning line says so; a call that returns in time starts over at 2 s.
- **A script's colour on a container reaches its children** (#96). A skin script that returned
  `params.color` for a container recoloured only what the container draws itself (separators, a
  box's title); its children kept the colour they had inherited before the scripts ran. Now a
  child that sets no colour of its own takes it, at any depth, as it would take the skin's. No
  bundled script recolours a container, so no bundled bar changes.
- **A short time to a reset is rounded, not cut** (#130). When the bar is tight, a duration keeps
  only its largest unit, and that unit was cut: a 5-hour reset 1 h 49 min away read `1h`, almost an
  hour early. It is now rounded to the nearest: `2h`; 4 h 59 min reads `5h`, 23 h 40 min `1d`. The
  full form (`1h49m`) is unchanged.
- **A rate-limit reading that cannot be real no longer wins the account's pool** (#124). The pool
  keeps, per window, the reading that changed last, so one made-up reading (a reset in the year
  2255) overrode every session's and every bar of the account showed a 5-hour reset in `999d`. A
  reading whose reset is further ahead than its window (5 hours, 7 days, plus an hour for clock
  skew), or whose percentage is negative or not a number, is now left out of the pool and of the
  mugshot's health, and one already in the pool is dropped. Above 100 % counts as 100 %.

### Changed

- **A new session shows its bar empty instead of `gamebar: offline`** (#35). For its first second,
  before the render daemon has drawn it, a session printed the offline line although the daemon
  was running. It now shows the skin drawn empty and grey: every number at zero, texts empty, the
  mugshot's default face and a silent chat, so the bar takes its shape at once. The daemon keeps
  this blank frame drawn for the session it saw last; when no daemon runs, the offline line stays.
- **Headless runs no longer pay for the bar's probes** (#39). A `claude -p` run (started by other
  tools' hooks and scripts) fires the hooks like any session but never draws a bar, and each one
  still started `git` up to three times and `tasklist` once. The hooks now probe git and count
  the Git Bash shells only for a session whose status line has drawn, which a headless run never
  does; it gets its journal lines and nothing else. At a session's start the hook waits for the
  first draw as before, so the branch still shows from the start.

### Added

- **`claude-game-bar test-card` keeps the glyph step you confirm** (#38). After the card it asks
  which step looks right and saves the answer in the user directory (`glyphs.json`) for that kind
  of terminal (VTE, Windows Terminal, VS Code, …), so every session in such a terminal draws it,
  for example octants on a VTE terminal that the bar would give wedges. `auto` goes back to the
  bar's own pick, `GAMEBAR_GLYPHS` still wins over both, and `uninstall` forgets the answers.

## [3.0.0] - 2026-11-23

The skin engine is new, and the skin format with it: a breaking change for skins of your own.
Saved skin choices keep working.

### Changed (breaking)

- **A new skin engine and format** (`docs/ideation/2026-11-20-skin-component-system.md`). A game
  keeps its skins in one file, `src/games/<game>/<game>.toml` (`version = 2`), as named entries
  of one tree of components. The containers are `anchor`, `list`, `box`, `grid`, `layers` and
  `switch`; the visuals `text`, `number`, `bar` (was `progress`), `meter` (was `icon-row`),
  `state` (was `icon`), `sparkline`, `columns` (was `equalizer`), `scroll` (was `scroll-list`),
  `chat`, `sprite` (was `animation`) and the `label`. Every node shares one size contract
  (`width`, `min_width`, `max_width`, `grow`, `rows`, `min_rows`), `priority` marks what may be
  dropped, `empty` replaces `when_absent` and `when_empty`, and any parameter may be a variable
  or an expression. See CONTRIBUTING.md, *Skins*.
- **A skin file of the old format is not drawn.** A skin of your own in
  `~/.claude/claude-game-bar/skins/` that has no `version = 2` falls back to the default game,
  with a warning under the bar. Rebuild it from a copy of a game's skin file.
- **Old skin names still work and keep their size.** `doom-full` and `doom-standard` draw `doom`;
  `doom-minimal` and `doom-compact` start at the balanced and the compact DOOM bar and never draw
  a taller one; `doom-line` is the one-row bar. Saved choices, `GAMEBAR_SKIN`, presets and themes
  all go through the same names.
- **`minecraft-compact` now draws the one Minecraft skin**: it has no form of its own. Below six
  rows the Minecraft bar gives up its hotbar and keeps hearts, hunger and the XP bar.
- **With no choice saved, the bar draws the new default game**, not DOOM. Choose DOOM with
  `claude-game-bar skin doom`.
- **The DOOM mugshot and the Minecraft HUD are exactly in the middle** of the terminal at every
  width, and each side gives up its boxes inside its own half (SAVE from the left; SYSTEM, TASKS
  and AGENTS from the right). The tall DOOM bar fits a 6-row budget, its boxes giving up title
  rows. The 3-row DOOM bar draws MODEL and USAGE left of the mugshot and ACTIVITY right of it, and
  leaves the cost out.
- **A script's `selected`** may be one index or a list of indices or child ids, so a grid can
  select several cells; a script's state is kept per placement of its node.
- **Sizes in a skin stop at 1000 columns and 200 rows** (`width`, `min_width`, `max_width`,
  `rows`, `min_rows`, and a kind's `gap`, `padding`, `columns`, `count`). A larger value, written
  or computed, is reported under the bar and its default is used.

### Added

- **The default game**, built into the bar: one row with the model, effort and modes, the
  context, both limits with their resets, the folder and the CPU cores. It needs no download and
  works offline from the first run.
- **Expressions and variables in skins**: `color = "= case when $context.hp > 80 then $bad else
  $good end"`, `"$panel"` from the game's `[vars]`, every metric under its catalogue id. They are
  read by the bar itself, never run as code.
- Two metrics, `save.leanctx.share` and `save.lingua.share`: the share of the original tokens
  that lean-ctx and LLMLingua saved this session, as a percentage. LLMLingua's share is its
  last saved percentage, or comes from its compression ratio when that is all it reports.
- **A skin that fails while it is drawn no longer blanks the bar.** The default game's default
  skin is drawn instead, and the line under the bar names the skin and the error.
- Every metric in the catalogue has a semantic type (percent, count, money, duration, time,
  ratio, label, name, enum, flags, counts, items, series, channels, conversation), and the
  formatted types have one bounded formatter each, so a value is never wider than its type
  allows.

### Changed

- Metric values are raw where they used to be text: `cost.total` is dollars, `usage.reset5h`,
  `usage.reset7d` and `sys.session` are seconds, `sys.clock` is the local time of day in seconds
  since midnight, `act.tasks` is `[done, total]`, and `save.leanctx` and `save.lingua` are token
  counts (their shares are the `.share` metrics). Whatever draws them formats them, so a narrow
  bar can take the compact form (`4h` instead of `4h59m`). A skin script that read these values
  as text gets numbers now. The chat's facts (`{cost}`, `{reset5h}`, `{clock}`, `{tasks}`,
  `{saved}`, ...) stay display strings of the same form, written by the same bounded formatters:
  a reset of 10 hours or more drops its minutes (`12h`), a cost of $100 or more its cents, and
  more than 99 tasks show only the done count. `{saved}` and `{lingua}` read "1.2k 23%", the share
  replacing LLMLingua's ratio.

### Removed

- The `loc.churn` metric ("+185 / -62"): `loc.added` and `loc.removed` carry the same. The chat's
  `{removed}` fact now comes from `loc.removed`.

### Fixed

- After the account's usage was reset by hand, the bar kept showing the limits as used up (100 %
  for the week): the readings pooled across sessions took the higher percentage of the same
  window, as if usage could only rise. The pool now keeps, per session, when its reading last
  changed, and the reading that changed last wins; a chat idle since an older 5-hour window no
  longer brings its old numbers back.
- The right edge of every box was one column short on its content rows: the box's right padding
  showed the terminal's background instead of the panel.
- The USAGE values took their short form (`4h`, `3d`, `55`) as soon as the box narrowed at all,
  though their bars had room to give. Children that grow now shrink first, so the values keep
  `4h48m`, `3d20h` and `55%` until the bars are at their minimum. The context and RAM
  percentages take a reset time's five columns, so the four USAGE bars are one length.
- A meter given a width between its gap steps left the extra columns blank after it, and the
  columns rounding left over always went to the first child of a list. A meter now asks for its
  room in whole gap steps, and those columns go to the child furthest from its natural size, so
  the Minecraft hunger keeps its spaces next to the hearts on a narrow terminal.
- **Minecraft:** two spaces between the hearts and one between the shanks when there is room, as
  proposed in #84 by @mostodont01 (the hotbar items were already centred in their equal slots).
  The extra spaces come from room to spare, so the HUD is as wide as before.
- Claude Code cut the bar's right end with `…` (#37): it draws the status line 2 columns in and
  keeps the last 2 columns free, and the bar counted only the first 2. The bar now takes the
  terminal's width less 4 columns (`GAMEBAR_INDENT`, default 4), so a terminal too narrow for it
  degrades the bar instead of cutting it.
- After its source changed (a `git pull` in a checkout, an upgrade in place) the render daemon
  exited and nothing started a new one until the session's next hook, so an idle session greyed
  out and then showed `gamebar: offline`. The daemon now starts its successor from the new source
  itself once its address is free, while a session still uses the bar.

## [2.2.0] - 2026-11-18

### Fixed

- The AGENTS box named parallel subagents of one type after each other's launches (in a real
  session, three of five reviews wore another review's label) and dropped a subagent after five
  minutes although it was still running. The bar now reads each subagent's own description from
  the record Claude Code keeps next to the session's transcript, keeps a subagent until its
  SubagentStop (or until Claude Code marks it finished, should the Stop be lost), and matches a
  launch that names no type to a general-purpose subagent when there is no record.

### Changed

- DOOM: the mugshot sits in the middle of the terminal, whatever its width, with the boxes right
  against it on both sides. When one side is too wide for its half the mugshot moves away from it;
  when nothing fits, boxes drop and the smaller skins follow as before.
- DOOM: the mugshot no longer jumps as it animates, and no wide gap is left beside the face. Every
  frame is drawn on one canvas the size of the largest frame (the faces looking aside are wider),
  and the mugshot is exactly as wide as that canvas.

### Added

- Skins: an `animation` without a `width` is as wide as its largest frame at its `rows`, every frame
  drawn on that one canvas. A row's `center_sides = "close"` puts the children on both sides of its
  `center` right against it.
- The chat's model family is learned. The bar starts from Fable 5.2, Opus 5.5, Sonnet 5.5 and
  Haiku 5.5, and every model a session runs (or consults as its advisor) teaches it: a newer
  version replaces its tier's model, a new tier joins. It is kept in
  `~/.claude/claude-game-bar/models.json`, so the Minecraft chat's players follow Anthropic's models
  without a release. The metric `model.family` holds it.

## [2.1.0] - 2026-11-18

### Added

- The chat's facts include `family`, the current Claude model family by display name. The Minecraft
  chat casts its other players from it (`@claude-game-bar/minecraft` 1.0.1), so a new model generation
  no longer needs a new asset package; its own list, now with Fable 5.2, stays as the fallback.
- The metric `loc.removed`, the lines removed in the session, next to `loc.added`.

### Fixed

- The 5-hour reset time could go missing from the bar. The rate limits pooled across sessions kept
  an old 5-hour reading without a reset time because its percentage was higher; now a reading that
  names its window beats one that does not, and a window that has already reset is ignored.
- Two Claude accounts on one machine no longer mix their rate limits. The bar pools the rate limits
  and learns the mugshot's rate-health per account: it reads which account is logged in from Claude
  Code's `.claude.json` (in `CLAUDE_CONFIG_DIR` or the home directory) and keeps only a short hash of
  its id in the file names. Before, a session could show another account's 7-day reset time. Without
  a readable account the bar keeps the one shared pool, as before.
- DOOM: the effort icon sits right after the model's name instead of at the box's edge, and the
  lines added and removed are green and red again (`+185 / -62`).

### Changed

- For contributors: a game's asset package lives in `packages/<game>/` instead of
  `games/<game>/assets/`, so the top-level folder no longer reads like a second `src/games/`.
  `packages/README.md` describes it. The duplicate `images/mugshot-wad/` (byte for byte the same
  sprites as `images/mugshot/`, never published) is gone, and the two illustrations of the original
  ideation moved to `docs/images/`. Nothing changes for users: the published asset packages are
  the same.
- The README is for users again; how the bar is built moved to the new `docs/architecture.md`,
  and every plan and ideation document starts with its status.
- The backlog is GitHub Issues now; `docs/BACKLOG.md` maps the old IDs to them. The early design
  notes in `docs/port/`, `docs/superpowers/` and `docs/brainstorms/` are removed (they stay in the
  git history).

## [2.0.0] - 2026-11-17

Games become skins. The bar is a tree of shared elements, and a skin describes that tree as data:
which metrics it shows, in which visuals, how they are laid out, and the scripts and game assets
it uses. DOOM and Minecraft are rebuilt as skins, and you can compose, name and keep your own. This
is a major release: presets in the old format no longer draw.

### Upgrading
- Run `npm i -g claude-game-bar@latest && claude-game-bar install`. A bar set up with 1.x keeps
  its look without it too: the saved theme picks the game, and the `GAMEBAR_PRESET` an older
  `install` wrote picks the DOOM size (`full`, `standard`, `minimal` draw `doom-full`,
  `doom-standard`, `doom-minimal`). `install` then saves that choice as a skin and removes the
  preset setting it wrote.
- **Your own preset file no longer draws.** A `GAMEBAR_PRESET` that names a file the bundled game
  does not know draws the chosen game's skin instead, with a warning under the bar naming the
  file. To rebuild it, copy the bundled skin closest to it
  (`src/games/<game>/skins/*.toml` in the package) to
  `~/.claude/claude-game-bar/skins/<name>/<name>.toml`, set `name = "<name>"` in it, change it to
  match your preset, and run `claude-game-bar skin <name>`. The README section *Your own skin*
  shows the format.
- The first time a skin needs a game's images or scripts, the bar installs that game's asset
  package from npm in the background; until then the mugshot is blank and a warning names the
  package. `install` and `skin <name>` install it right away.

### Changed
- **Skins replace themes and presets.** The bundled skins are `doom-full` (the default),
  `doom-standard`, `doom-minimal`, `doom-compact`, `doom-line`, `minecraft` and
  `minecraft-compact`. `claude-game-bar skin <name|next|list>` switches
  between them; `theme` still works as another name for it, and a game's name picks its default
  skin. The choice is saved in `~/.claude/claude-game-bar/skin.json`.
- **`GAMEBAR_SKIN` replaces `GAMEBAR_PRESET`.** It is forwarded per session, so a project can set
  its own skin. `install --skin <name>` writes it; `install --project` and `--local` always do.
  `install --preset <size>` still picks the size of the current game's skin.
- **Game assets are their own npm packages**, `@claude-game-bar/doom` and
  `@claude-game-bar/minecraft`, no longer part of `claude-game-bar`. The bar installs the version
  its release pins, with npm's package scripts disabled, into
  `~/.claude/claude-game-bar/assets/`, and `install` removes versions no skin drawn within 30 days
  uses.
- **Narrow and short terminals:** elements shrink first, then drop in the order of the priorities
  the skin gives them, and then the bar switches to the smaller skin the skin names (`doom-full`,
  `doom-standard`, `doom-minimal`, `doom-compact`, `doom-line`; `minecraft`, `minecraft-compact`).
  The bar also takes at most a third of the terminal's rows, so a short terminal gets a lower
  skin: `doom-compact` is three rows high and `doom-line` one. `GAMEBAR_MAX_ROWS` sets the limit
  yourself.
- **The MODEL box shows the thinking, fast-mode and output-style settings as icons:** 💡 thinking
  on, 👄 off; 🏃 fast mode on, 🚶 off; 👷 default style, 💁 explanatory, 🙋 learning, 🎨 a style of
  your own.
- **Minecraft's chat stays at the terminal's left edge** and its HUD sits in the middle of the
  terminal. The hearts stand a space apart, as long as the hunger row.
- **DOOM and Minecraft look different in places.** They are rebuilt from the shared elements and
  were not made to match 1.x exactly.
- **Configuration can now run code.** A skin can attach scripts to its elements: DOOM's mugshot
  face and Minecraft's highlighted hotbar slot are scripts. Scripts are trusted code, like any
  program you install; the bar runs them only from your own skin folders and the game packages it
  installed, and never downloads code from anywhere else. They run only in the render daemon,
  each call within a time budget; the one-shot status line runs none, so its mugshot shows the
  idle face.

### Added
- **Your own skins** in `~/.claude/claude-game-bar/skins/<name>/<name>.toml`, with their own
  images and scripts beside them. A skin may use the assets of any game, such as the DOOM mugshot
  in a Minecraft-style bar. An update never changes them.
- **A warning line under the bar.** A part of a skin that no longer holds (an unknown element,
  metric or parameter), a script that fails and a missing asset are skipped, the rest is drawn,
  and one dim line `gamebar: <the first problem> (+N more)` shows for a minute.
- **`when_absent`** keeps an element in place while the session does not report its metric:
  `"empty"` or `"full"` draws it as if the value were empty or full.
- **The chat is a standard element.** Its questions and answers about the session's metrics play
  in any skin with a chat, also in the one-shot status line; a game or skin adds conversation
  libraries, and a skin can drop, replace or add conversations by key.

### Fixed
- The render daemon takes `GAMEBAR_EVENTS`, `GAMEBAR_LLMLINGUA` and `GAMEBAR_SAVINGS_STATE`
  (and their `DOOMBAR_*` names) from each session, like the other forwarded settings. Before,
  every session sharing the daemon read the savings files of the session whose hook started it.
- A preset setting that names a missing file no longer prints an `ENOENT` stack on stderr in the
  one-shot status line or leaves the session blank in the render daemon. The bar draws the chosen
  game's skin with the warning described under *Upgrading*.

### For maintainers
- Asset packages publish from `master` through `.github/workflows/publish-assets.yml`, with
  trusted publishing and provenance, from the GitHub environment `npm-assets`. The npm
  organisation `claude-game-bar` exists, and `@claude-game-bar/doom` and
  `@claude-game-bar/minecraft` 1.0.0 are published and pinned with their integrity in the game
  manifests. Before the first asset change, configure trusted publishing for both packages against
  `publish-assets.yml` and the `npm-assets` environment, then require two-factor authentication
  and disallow tokens for both. `CONTRIBUTING.md` has the steps.
- With two installations wired at once (a checkout with `install --local` over a global
  install), both sets of hooks wrote every event into the session's journal, so the bar counted
  activity and errors twice. The hooks of the installation that does not draw the session now
  step aside: no journal line, no snapshot, no daemon supervision. Both installations need this
  release for it; an older one keeps writing as before.

## [1.0.0] - 2026-11-15

`claude-doom-statusbar` is now `claude-game-bar`: the same bar under a name that belongs to no
single game. The package, the command, the repository (`99LevelsUp/claude-game-bar`), the
settings and the bar's files carry the new name. Every theme and preset draws exactly the same
bar as 0.15.0.

### Upgrading
- Run `npm i -g claude-game-bar && claude-game-bar install`. `install` takes over the old
  installation in `~/.claude/settings.json` and removes the global `claude-doom-statusbar`
  package; see *Added*. The bar may show `gamebar: offline` once, for a few seconds, while the
  old render daemon exits and the new one starts.
- A repository wired with `claude-doom-statusbar install --project` or `--local` is out of the
  installer's sight: run `claude-game-bar install --project` (or `--local`) in it again.
- The README section *Moving from claude-doom-statusbar* has the details.

### Changed
- **The package and its command are `claude-game-bar`.** 1.0.0 ships only that command; the
  `claude-doom-statusbar` command goes with the old package.
- **Settings are named `GAMEBAR_*`**, in place of `DOOMBAR_*`. The state path is
  `GAMEBAR_STATE`, in place of `MUGSHOT_STATE`.
- **The bar's files are renamed:** the runtime directory `gamebar` (`$XDG_RUNTIME_DIR/gamebar`,
  on macOS `$TMPDIR/gamebar`, otherwise `/tmp/gamebar-<uid>`), the file prefix `gamebar_`, the
  face cache `gamebar_faces_`, the Windows pipe `gamebar-<hash>`, the theme file
  `~/.claude/gamebar-theme.json` and the status line client `src/gamebar-client.sh`. The
  offline line reads `gamebar: offline`.
- **The code is a platform plus game parts.** `src/` is split into `platform/`, `metrics/`,
  `kit/` and `games/<game>/`; the games are reached only through the registry in
  `src/games/index.js`, and each game's presets and images live in its own folder.
  `CONTRIBUTING.md` describes how to add a game.

### Added
- **`install` takes over an installation of `claude-doom-statusbar`** in the settings file it
  writes: the `statusLine` and the hooks point at the new package, with one set of hooks; the
  `DOOMBAR_*` settings become `GAMEBAR_*`; a preset path into the old package becomes the same
  preset in the new one; the saved theme moves to the new theme file.
- **A user-level `install` removes the old global package.** It stops the old render daemon
  (only a process it has confirmed as that daemon), then runs
  `npm uninstall -g claude-doom-statusbar`. After that it moves the old learned state (the
  shared rate limits, the rate-health estimate and the savings totals) to the new names and
  deletes everything else the old package left: its files in the temp or runtime directory, the
  old runtime directory once empty, and `~/.claude/doombar-theme.json`. If npm cannot remove the
  package, the install still succeeds and prints the command to run. `install --project` and
  `--local` never remove it.
- **`install --keep-old`** keeps the old package and everything it uses, and prints the command
  that removes it later.
- **Settings backups:** `settings.json.bak` is written only when the settings change. The
  install that takes over an old installation also keeps `settings.json.bak-claude-doom-statusbar`,
  written once.

### Deprecated
The old names keep working, so a setup that has not moved yet keeps its bar. These fallbacks
will be removed in a later 1.x release, marked as breaking:
- `DOOMBAR_*` environment variables, and `MUGSHOT_STATE`, are read when the `GAMEBAR_*` name is
  not set;
- `~/.claude/doombar-theme.json` is read while `~/.claude/gamebar-theme.json` is missing;
- learned state under the old file names, and in the old runtime directory `doombar` (only when
  it is a private directory of this user), is read while the new file is missing;
- a missing preset path in the old top-level `presets/` folder finds the bundled preset of the
  same name;
- `src/doombar-client.sh` still runs the client, so a `statusLine` that names it keeps working;
- the stale-file sweep and `uninstall` also clean up files under the old names.

## [0.16.0] - 2026-11-15

The last release of `claude-doom-statusbar`, published from the `release/0.16` branch. The bar
continues as `claude-game-bar` 1.0.0.

### Added
- **A permanent row under the bar saying the bar has moved, and how to switch:**
  `npm i -g claude-game-bar && claude-game-bar install`. A terminal narrower than the row gets a
  shorter wording. `install` and `uninstall` print it too.

## [0.15.0] - 2026-11-13

### Added
- **The render daemon and its fast client on Linux, and on macOS with bash 5.** A status line
  tick no longer starts Node there: `install` writes a command that hands the tick from
  `/bin/sh` to bash, which prints the frame the daemon already drew. A tick costs about as much
  as starting bash: about 4 ms on a Raspberry Pi 5, against 255 ms for the one-shot renderer,
  and 3 ms against 40 ms on a GitHub Linux runner. Without a bash 5, as on a stock Mac, the
  one-shot renderer stays. Run `claude-doom-statusbar install` once after upgrading to switch;
  running sessions pick it up at their next tick. macOS with bash 5 is not tested on a real Mac
  yet.
- **`install --local`** writes the project's `.claude/settings.local.json`, which overrides
  `settings.json`, for a checkout wired to itself.

### Changed
- **On Linux and macOS the bar's files leave the shared `/tmp`.** Other users could read them
  there, and plant some, such as the face cache, whose text goes straight to the terminal. They
  now live in a private directory: `$XDG_RUNTIME_DIR/doombar`, on macOS `$TMPDIR/doombar`,
  otherwise `/tmp/doombar-<uid>`, mode 0700. A directory that is not this user's own is never
  read or written; the bar shows `doombar: offline` instead. The runtime directory is cleared at
  logout, so a session resumed after one starts its HUD state afresh. Files a previous version
  left in `/tmp` are not moved; a reboot clears them. `DOOMBAR_RUNTIME_DIR` sets the place.
- **Each session's glyphs follow its own terminal on Linux too:** `TERM` and `VTE_VERSION` now
  travel with the session to the daemon.
- **`uninstall` stops the render daemon on Linux and macOS too** and removes its files from every
  place the runtime directory can be. It asks the daemon to stop, kills it after 3 s if it has
  not, and kills only a process it has confirmed as this installation's daemon.

### Known issues
- `install --local` in a checkout that is also installed globally registers the hooks a second
  time (backlog D-16). Wire a development checkout with one or the other.

## [0.14.0] - 2026-11-11

### Added
- **One render daemon per installation, on Windows with Git Bash.** The statusLine is now a
  small bash client that uses builtins only and starts no process: it hands the session's data to
  the daemon and prints the frame the daemon has already drawn. The daemon gathers the
  machine-wide data once, draws every session's bar about twice a second at below-normal
  priority, and exits after 10 minutes without a session. A frame past its deadline turns grey
  and ends in `OFFLINE`, so old values never pass for live ones. The hooks start the daemon,
  replace one that hangs or is outdated, and leave it alone while the machine is busy, since it
  is then starved rather than hung. After a global upgrade run `claude-doom-statusbar install`
  once to move the statusLine to the client. Linux and macOS keep the one-shot render for now.
- **The installer makes sure Linux can draw the emoji.** On Linux, `install` asks fontconfig
  whether a font covers the bar's emoji. If none does, it downloads Noto Color Emoji v2.051,
  checks its SHA-256 and installs it for the user (`~/.local/share/fonts`, no `sudo`), then runs
  `fc-cache`. It installs nothing over SSH and skips Windows and macOS, which ship emoji fonts.
  `--no-fonts` or `DOOMBAR_NO_FONTS=1` turns it off.
- **`claude-doom-statusbar test-card`** prints every glyph step and the mugshot drawn at each,
  then names the step the bar picked for this terminal.
- Snapshot tests that pin what the DOOM presets and the Minecraft hotbar draw, and a Linux test
  workflow that runs the suite on every push to `master`.

### Changed
- **The mugshot no longer needs chafa.** The bar converts the face to block glyphs itself, at
  any height, so no process starts to draw it and it looks the same with or without chafa
  installed. The conversion samples the sprite smoothly and picks each cell's glyph by its shape,
  as chafa does; side by side with chafa on all 42 faces it drew the cleaner outlines. The
  pre-rendered `.ans` faces are gone from the package, and chafa is no longer used at all.
- **The face's glyphs follow the terminal.** Windows Terminal, kitty and Ghostty get octants,
  VS Code, WezTerm and VTE terminals wedges, tmux, screen and unknown terminals half blocks,
  which every font draws. `DOOMBAR_GLYPHS` overrides the pick, and the presets' `[mugshot]
  glyphs` key caps it for the face.
- **Finished tasks stay in the count for the whole session.** Ten seconds after the last task
  settles only the task list empties; the count no longer drops back to zero. When Claude Code
  cleans up a finished list (it deletes the task files and keeps `.highwatermark`), the tasks
  up to that mark still count as done, including after a reboot or `--resume`.

### Fixed
- **Tasks survive a reboot and `claude --resume`.** The bar knew tasks only from its journal in
  the temp directory, which a reboot wipes, so a resumed session showed 0/0 with tasks still
  open. It now reads Claude Code's own task list in `~/.claude/tasks/<session id>/` (or
  `CLAUDE_CODE_TASK_LIST_ID`), and fills in from the journal the order and the tasks it saw
  deleted.
- **The bar no longer leaves piles of small files in the temp directory.** A session's files
  are deleted when it ends (a new `SessionEnd` hook; re-run `install` to add it), keeping only
  its savings total for a later resume. Sessions that never showed a bar, such as headless
  `claude -p` runs, which were most of the files, are swept after an hour
  (`DOOMBAR_UNRENDERED_TTL`) instead of a week. The savings files, which were never swept, now
  are, and a failed atomic write no longer leaves its `.tmp` behind.
- **Every per-session file follows `MUGSHOT_STATE`.** The probe markers, the advisor cache and
  the savings file used to go to the system temp directory regardless, so `npm test` wrote into
  the machine's real temp directory. The test suite now leaves nothing there.

## [0.13.1] - 2026-10-31

### Changed
- **Minecraft theme: hearts and hunger swapped.** Hearts are now the 5-hour limit (so running
  out of it empties them and shows "You died!", like in the game) and the 🍖 hunger is the
  context window. The chat lines about food and hearts follow.

### Fixed
- **Usage limits now match across chats.** Rate limits belong to the account, but Claude Code
  only refreshes a chat's copy when that chat calls the API, so an idle chat kept showing old
  numbers (12% on the 7-day bar while another chat was at 16%). Every render now pools its
  reading into a shared file in the temp directory and shows the freshest one any chat has
  seen: per window, a later `resets_at` wins, and within a window the higher percentage wins
  (usage only rises). Brand-new chats show the limits before their first message, and the
  mugshot's rate-based health uses the same shared numbers. `DOOMBAR_RATELIMITS_SHARE=0` turns
  it off. Context (the hunger / HP bar) stays per chat: each chat has its own.

## [0.13.0] - 2026-10-31

### Changed
- **The Minecraft chat now says everything the status bar knows.** The hotbar's nine slots are
  configurable, so the chat is where every session fact gets said: session name and project,
  branch, changed files, lines added and removed, push/pull, PR, effort, thinking and fast mode,
  permission mode, output style, advisor, context, both usage limits with their resets, cost,
  running agents (with what they're doing), the current, next and last-finished task, errors,
  token savings, CPU per core, RAM, disk, zombie shells, session length and the time. Some lines
  only appear when they fit (a warning when context is nearly full, "skip the night" after 9pm),
  and a question is only asked when its answer is known. New `session.title` metric: the
  session's real name (`/rename`), never its id.
- **The chat is as wide as it can be and wraps instead of cutting off.** It takes all the room
  left of the hotbar, up to its longest message, and a message that still doesn't fit continues
  on the next line, like the game's chat. Narrow the terminal and more messages wrap; the newest
  stays at the bottom.
- **The hotbar theme is now just `minecraft`** (it was `minecraft-hud`). The old name still works,
  both typed (`theme minecraft-hud`) and as a saved choice from 0.12.x.

### Removed
- The box-style `minecraft` and `satisfactory` themes from 0.12.0 (DOOM's layout with restyled
  boxes) and their pixel-art mugshots, along with the `[mugshot].face` option. A saved
  `satisfactory` choice falls back to `doom`. The `icons` render type and `[bar].title_color`
  stay as general preset options.

## [0.12.1] - 2026-10-31

### Added
- **`minecraft-hud` theme: the in-game survival screen** instead of a row of boxes:
  - 10 hearts (context left) across the left half and 10 🍖 shanks (5h limit left, 🦴 when
    eaten) across the right;
  - the XP bar (7-day usage, level = its percent);
  - a 9-slot hotbar with a session stat in each slot (context size, cost, changed files, lines
    added, agents, tasks, errors, CPU, clock), drawn with heavy box lines. Slots are an odd 7
    columns wide so values centre exactly. The selected slot jumps to what just happened (error, write, finished task) and
    wanders on its own when idle;
  - a Minecraft-style chat on the left, a long pre-written script that loops (no tokens). The
    running model is always one of the speakers, its name coloured by reasoning effort (low red,
    medium orange, high green, xhigh aqua, max a drifting rainbow). Answers to questions arrive
    within 2 s, other messages after a varied 3-10 s pause, and a few lines quote live session
    values.
  It flashes the hearts on errors, turns them gold while invulnerable, and shows "You died!" when
  out of usage. Narrow terminals hide the chat, drop slots from the right and halve the hearts.
  It's centred on the true middle of the terminal (Claude Code draws the status line 2 columns
  in; `DOOMBAR_INDENT` overrides). Configured by `presets/minecraft-hud.toml`
  (`[bar] layout = "hotbar"`, `[hotbar]`, `[hotbar.react]` and nine `[[slot]]` entries).
- Screenshot of `minecraft-hud` and a "Switching themes" guide in the README.
- `loc.added` metric: lines added this session as a plain number; `model.effort_level`: the raw
  reasoning effort level.

## [0.12.0] - 2026-10-31

### Added
- **Game themes: Minecraft and Satisfactory**, alongside the original DOOM look. Switch live with
  `claude-doom-statusbar theme <doom|minecraft|satisfactory>` (or `theme next` to cycle, `theme`
  to list). The choice is saved to `~/.claude/doombar-theme.json` and read on every render, so it
  applies on the next refresh with no restart; `DOOMBAR_THEME` overrides it for one shell.
  - **minecraft**: hearts for context left, a hunger row for the 5h limit, an XP bar for the 7-day
    one, plus PLAYER / SURVIVAL / WORLD / REDSTONE / PETS / ADVANCEMENTS / F3 DEBUG boxes.
  - **satisfactory**: a POWER GRID box (the 5h limit is the grid load, the 7-day one the
    batteries), FACTORY, PRODUCTION, DRONES, MILESTONES and HUB.
  - Each theme has its own original pixel-art mugshot (a blocky miner, an engineer's helmet whose
    visor colour tracks health) that reacts to the same events as the Doomguy face, with a health
    caption underneath. It's drawn from code, so it needs no chafa.
- `icons` render type: a row of glyphs filled by value (`glyph`, `empty_glyph`, `count`,
  `invert`, `empty_color`, `show_pct`, `suffix`), e.g. hearts.
- `[bar].title_color` sets the box-title colour, and `[mugshot].face` picks the face
  (`doom` | `minecraft` | `satisfactory`).

## [0.11.6] - 2026-08-27

### Fixed
- **The journal sweep now cleans the directory it actually writes to.** 0.11.5 read `os.tmpdir()`
  directly while honouring `MUGSHOT_STATE` for the files it created, so a run with the checkpoint
  relocated deleted from the real temp directory instead of the relocated one. The test suite does
  exactly that, which means `npm test` was quietly sweeping the developer's own temp directory.
  The sweep is now scoped to the checkpoint's own directory — identical in normal use, correct
  when relocated.

## [0.11.5] - 2026-08-27

### Fixed
- **Per-session state files are now cleaned up instead of accumulating forever.** Each session
  left a checkpoint, a journal and two markers in the temp directory, keyed by session id, and
  nothing ever removed them — a real box had **12 395 files / 10 MB**, including orphaned
  `<checkpoint>.<pid>.tmp` files from interrupted atomic writes. They are pure scratch (once a
  session ends its journal can never be read again), so `SessionStart` now sweeps the ones older
  than `DOOMBAR_JOURNAL_TTL` (default 7 days) alongside the journal reset it already did. The
  sweep is deliberately narrow: only our own `mugshot_` prefix, only the temp directory,
  non-recursive, never this session's own files, and never the cross-session shared state (the
  rate-health accumulator and the reap throttle are keyed by fixed names and excluded). A file
  whose mtime can't be read is kept, not guessed at. `DOOMBAR_JOURNAL_TTL=off` disables it.
  Runs in the async `SessionStart` hook, so the directory scan delays nothing.

## [0.11.4] - 2026-08-27

### Fixed
- **Upgrading no longer leaves the hooks on the previous version's code.** The installer skipped
  any hook entry it recognised as its own, so an install whose package path had moved — a fresh
  `npx` cache directory, or switching from `npx` to a global install — kept the *old* path in
  `hooks` while `statusLine` was replaced unconditionally with the new one. The result was a
  split install: the render ran the new version, every hook ran the previous one, and anything
  shipped in `hook.js` silently never took effect. Found while deploying 0.11.3, where it would
  have left the MSYS reaper active in the render and missing from the hook. Entries of ours that
  point somewhere else (or use the legacy shell form) are now re-pointed instead of skipped, and
  the install reports how many. A second run is still a genuine no-op.

## [0.11.3] - 2026-08-27

### Fixed
- **Windows: a 1-second refresh no longer poisons Git Bash.** On Windows every render is wrapped
  in Git Bash — `statusLine` has no exec form (its whole schema is
  `type`/`command`/`padding`/`refreshInterval`), so Claude Code always hands the command to a
  shell, and that shell is Git Bash whenever Git for Windows is installed. Neither
  `CLAUDE_CODE_GIT_BASH_PATH`, nor `CLAUDE_CODE_USE_POWERSHELL_TOOL`, nor `defaultShell` redirects
  it (all three measured with no effect; `defaultShell` governs only the `!` shell-mode prefix).
  Because `Git\bin\bash.exe` is a stub that re-execs `Git\usr\bin\bash.exe`, each render costs two
  MSYS initialisations. Healthy that is ~0.15 s apiece and nothing accumulates; the failure starts
  from a single **hung** init, which corrupts the shared MSYS section
  (`add_item ("\??\C:\Program Files\Git", "/", ...) failed, errno 1`) and then sustains itself — a
  poisoned `bash -c` hangs ~15 s before dying with `0xC0000005`, so at 1 Hz the wrapper population
  never reaches zero, the section never gets an instant with no holder, and it cannot heal. Git
  Bash ends up unusable machine-wide, `bash --version` included, on an intact install.
  **The refresh interval stays at 1 s on every platform**; the fix is a reaper that kills hung
  wrappers so the section can heal. It targets only `bash.exe` running this package's
  `statusline.js` past `DOOMBAR_MSYS_REAP_AGE` (default 10 000 ms, against ~300 ms healthy) — such
  a shell is already hung and its render lost. Measured effect: 15 233 ms + `0xC0000005` → 277 ms +
  exit 0. It runs from the hook on any event once live `bash.exe` reaches `DOOMBAR_MSYS_REAP_MIN`
  (default 4), **and** from the render, throttled to `DOOMBAR_REAP_TICK` (default 15 000 ms),
  because an idle session produces no hook events and idle is exactly when the 1 Hz timer is the
  only thing spawning shells. The render's kick is detached and unref'd, so it never delays a
  render (measured 207 ms with the reaper armed). `DOOMBAR_MSYS_REAP=0` disables both.
  The old claim that the render path made this flood "impossible by construction" was only ever
  true of the render's *children*, not of the wrapper Claude Code spawns above it.
- **Mugshot no longer reads bloodied at low usage from a physically impossible cap ratio.** The
  gross-sum estimator could learn `k = cap7d/cap5h < 1` — the 5h window resets ~33× more often
  than the 7d one, and every reset straddling two samples drops the new window's initial climb as a
  skipped negative delta, systematically deflating `sum5`. A `k < 1` (observed live at
  `489/1469 = 0.33`) then discounted the ample 7d budget and pinned health low (e.g. 5h at 24%,
  7d at 34% → health 22, near-bloodied). `k` is now floored at its physical minimum of 1
  (`cap7d ≥ cap5h`), so that case reads `min(rem7 × 1, rem5) = 66` — healthy. See
  `docs/ideation/2026-07-11-cap-ratio-accumulator-fix.md` for the estimator redesign (paired
  instantaneous deltas + EWMA/median, decay/TTL, atomic writes) that removes the underlying bias.
- **Mugshot health is now consistent across concurrent sessions.** The cap-ratio accumulator
  (`k = cap7d/cap5h`) was stored per session, so each session re-learned `k` from scratch and —
  because the 7d window barely moves within one session — almost always stalled at `k = 1`. Two
  sessions on the *same account* could therefore show wildly different health (e.g. 24 vs 93).
  Rate limits are account-wide, so the accumulator is now a single global file: one shared `k`,
  identical health everywhere, and it also captures movement that happened while a given session
  wasn't sampling.

### Added
- **`--refresh N` on the installer.** Sets `statusLine.refreshInterval` explicitly; `0` omits the
  key so the HUD renders on events only. Defaults to `1` on every platform.

### Changed
- **Cold-start health now uses the 5h clip alone instead of `k = 1` min-remaining.** Before the
  cap ratio is known, guessing `k = 1` wrongly scaled the slow 7d window 1:1 and dragged health
  down (e.g. 7d at 76% pinned health to 24 from the first render). Health now ignores the 7d
  window until `k` is actually measured: `health = rem5` when the ratio is unknown,
  `min(rem7 × k, rem5)` once it's known. The one exception is death — a fully exhausted window
  (`rem == 0`) reads as dead regardless of `k`.

## [0.11.0] - 2026-06-25

### Changed
- **Mugshot health is now distance-to-wall weighted by the learned cap ratio**, replacing the
  time-to-exhaustion model from 0.10.0 (whose health dipped while actively working and rose when
  idle — unintuitive). Health now declines with how much budget is *consumed* and is flat when
  idle, like a depleting clip. The rate-limit caps are unknown, but their ratio is recoverable:
  the same usage is a larger %-step of the smaller cap, so `k = d(5h%)/d(7d%) = cap7d/cap5h`,
  accumulated from positive per-sample deltas (reset-robust). Health is then the nearer wall in
  5h-budget units — `min(100 − 5h%, (100 − 7d%) × k)` — which correctly picks the window you'd
  hit first without any token counts or subscription info. Exhausting the weekly (7d) window
  reads as dead even while the 5h clip is free, and stays dead until the 7d window resets. Until
  enough 7d signal exists, `k = 1` (plain min-remaining), so cold start is seamless.

## [0.10.0] - 2026-06-25

### Changed
- **The mugshot's health now tracks which rate-limit window you hit _first_, not which is
  proportionally fullest.** Anthropic exposes only `used_percentage` per window (no caps, no
  absolutes), so the binding window is derived from the _rate_ each percentage climbs —
  `time-to-exhaustion = (100 − used%) / d(used%)/dt`, normalised to a 5-hour clip. The absolute
  caps cancel, so this needs no token counts or subscription info. Health is the floor of that
  rate runway and the instantaneous level (tightest remaining %), so the face warns when you're
  burning fast _or_ simply near a wall — and a window that resets before it would exhaust, or a
  percentage drop (window rollover), no longer drags the face down. Rate is averaged over
  `DOOMBAR_RATE_WINDOW` (default 60s); before a baseline exists, health equals the previous
  snapshot metric, so cold start and context-only (API-key) setups are unchanged.

## [0.9.2] - 2026-06-25

### Changed
- **The installer now writes hooks in exec form** (`"command": "node", "args": [hook]`)
  instead of shell form (`"command": "node \"...\""`). On Windows, Claude Code launches
  shell-form hooks through Git Bash (`bash -c "node ..."`); wiring the hook into ~10
  events then spawns a bash per event, and concurrent bursts (especially at SessionStart
  across multiple instances) poison the shared MSYS section — the `add_item ... errno 1`
  flood. Exec form spawns node directly with no shell on any platform, so the hooks no
  longer create bash at all. `statusLine` has no exec form and stays shell-form (one
  sequential spawn per tick, not a concurrent burst). Existing installs are matched in
  either form, so `uninstall` still cleans up hooks written by older versions.

## [0.9.1] - 2026-06-25

### Fixed
- **`sys.zombies` no longer sticks at a stale spike.** The bash-count snapshot rode
  git's write-gated cadence, so non-write activity (PowerShell, Read, Grep) never
  refreshed it and a captured spike lingered on the HUD long after the real count
  dropped. It now has its own time-based gate (`DOOMBAR_MSYS_TTL`, default 4 s) that
  fires on any event, so the gauge tracks reality regardless of which tools run.

## [0.9.0] - 2026-06-25

### Added
- **Windows MSYS "bash flood" gauge (`sys.zombies`, 🧟).** On Windows every Claude
  Code hook and the Bash tool launch through Git Bash, so concurrent `bash.exe`
  inits can poison the shared MSYS section (`add_item ... errno 1`). The async hook
  now counts live `bash.exe` via `tasklist` (a direct exe — never through bash,
  which would feed the very flood being measured), piggybacked on the throttled
  git-snapshot event so it never runs on a render tick. The SYSTEM box renders the
  count with a count-tuned gradient (green ≤5, amber ~8, red ≥10). Win32 only —
  hidden everywhere else.
- **`tools/fix-msys.cmd`** — a manual, out-of-session repair script for the poisoned
  state. Pure `cmd.exe` (works even if bash is broken); locates `dash.exe`, refuses
  to run while any `bash.exe` is alive (rebaseall needs zero live MSYS processes or
  it corrupts `msys-2.0.dll`), then runs `rebaseall`. Never auto-triggered.

### Changed
- **The SYS box is now SYSTEM**, and the per-core CPU equalizer shares one row with
  the aggregate CPU %: a 🔥 icon, the per-core equalizer, and the CPU percentage
  right-aligned beside it (aligned with the disk bar's percentage below).
- **The scroll overflow marker (↑k/↓k) is now gold**, not the dim body colour, so
  the count of hidden rows in AGENTS/TASKS stands out.

## [0.8.1] - 2026-06-21

### Added
- **Configurable colour gradients.** A metric's `color` now accepts custom gradient
  stops — `[[value, "#hex"], ...]` pairs interpolated smoothly between stops. A single
  pair is a solid colour; adjacent stops (50/51) make a hard step. `color = "threshold"`
  is now a smooth green→yellow→red gradient (0/50/100) instead of hard 60/85 cutoffs,
  and applies to all progress visuals (bars, ammo, equalizer, coloured numbers).

### Fixed
- **`sys.cores` no longer flickers between 0 % and 100 %.** Per-core CPU was sampled
  over sub-second intervals where Windows' clock-tick quantisation dominates; it now
  holds the last reading until at least 1 s has elapsed, matching Task Manager.
- **`sys.cores` equalizer icon alignment.** Swapped the slider glyph (rendered one
  column wide in most terminals) for a bar-chart emoji that is reliably two columns,
  so the metric no longer shifts.

## [0.8.0] - 2026-06-21

### Added
- **`equalizer` render type** — a one-row VU-meter that draws an array of `0..1`
  values as side-by-side block columns, each coloured by its own value via the
  threshold ramp (green / yellow / red). Uses its own 9-level height ramp (empty
  through full block), distinct from the `spark` sparkline. When channels exceed
  the column cap they densify by averaging, so the rendered width stays fixed.
- **`sys.cores` metric** — per-core CPU utilisation as a `0..1`-per-core array,
  surfaced in the `full` preset's SYS box as a per-core equalizer beside the
  aggregate `sys.cpu`. Reuses the existing CPU snapshot cache.

## [0.6.0] - 2026-06-15

### Added
- **Marquee scrolling for overflowing text** (the "car radio" effect). Plain text
  that is too wide for its column budget now glides left until its tail shows,
  pauses, then glides back to the start and pauses again — ping-pong, advanced one
  step per statusbar refresh (a pure function of time, so renders stay
  deterministic). Applies to `scroll` and `list` rows (agent labels, task titles)
  and to plain `text`/`number` values. Values carrying ANSI/OSC escapes (coloured
  text, hyperlinks such as `loc.cwd`, `git.branch`, `pr.state`) are left untouched,
  since they can't be sliced by column without corrupting the escape sequence.
  The `full` preset caps the AGENTS and TASKS boxes (`max_width = 22`) so long
  labels actually scroll instead of stretching the box.
- **Responsive width with preset fallback.** As the terminal narrows, bars
  (14 → 4 cells) and text (24 → 10 columns) shrink together on one scale; overflow
  is handled by the marquee. When even the smallest layout no longer fits the
  terminal width (`COLUMNS`), the preset falls back to a smaller one via a new
  `[bar].fallback` key — `full → standard → minimal`. The chosen preset is the
  ceiling; widening recovers it. Stateless: each refresh re-reads `COLUMNS`, so it
  tracks live resizes.

### Changed
- **Renamed the `default` preset to `standard`** (`presets/default.toml` →
  `presets/standard.toml`). The default `DOOMBAR_PRESET` and installer help now
  reference `standard`. No back-compat alias — update any config that named
  `default`.
- **Trimmed the `standard` and `minimal` presets** so the fallback chain steps
  down in size. `standard` drops the SAVE and SYS boxes; `minimal` is pared to
  USAGE, PROJECT, and ACTIVITY around the mugshot, with PROJECT to the right of
  the face.

## [0.5.0] - 2026-06-12

### Changed
- SAVE box savings are now **per-session** instead of global. The lean-ctx row
  (🪶) sums tokens saved for files under the current working directory from
  lean-ctx's append-only `events.jsonl`, read incrementally by byte offset and
  accumulated in a per-session state file — so concurrent sessions no longer show
  identical numbers, and the figure follows you across `cwd` changes. The llmlingua
  row (📜) reads the per-session block keyed by `CLAUDE_CODE_SESSION_ID`. The
  compression rate is derived from each session's own accumulated totals.

## [0.4.0] - 2026-06-12

### Added
- SAVE box showing per-tool session token savings, read from the JSON files
  that lean-ctx (`~/.lean-ctx/mcp-live.json`, 🪶) and llmlingua
  (`~/.llmlingua-stats.json`, 📜) already persist — no plugin patching, no
  binary spawn. Rows read defensively: a missing file, malformed JSON, or zero
  savings omits the row, so the box collapses entirely when neither tool is
  installed. Shown in the `default` (after USAGE) and `full` presets.

## [0.3.1] - 2026-06-11

### Fixed
- Agent labels and task titles are clipped to 24 characters so a long subagent
  description or task title can no longer blow up the AGENTS / TASKS box width
  (mirrors the existing PROJECT box clip).

## [0.3.0] - 2026-06-11

### Added
- PROJECT box now shows the session name on its first row (from `session_name`,
  falling back to `session_id`), clipped to 24 characters.

### Changed
- PROJECT box merges the changed-file count and pull/push (ahead/behind) onto a
  single row: files first, then pull/push.

### Fixed
- Repository and branch names are clipped to 24 characters so a long name can no
  longer blow up the PROJECT box width and push other boxes off screen.

## [0.2.0] - 2026-06-11

### Added
- Scroll overflow marker (`↑k` / `↓k`) is now right-aligned at the end of the
  row in the TASKS and AGENTS boxes, instead of prefixing the first/last row.
- Task status icons are now 2-column emoji so rows align and stay vivid:
  completed ✅, deleted ❌, in_progress ⏩, pending 🎯.

### Changed
- README HUD image now has a transparent background around the boxes and mugshot.

### Fixed
- Deleted tasks now scroll out of the TASKS box together with completed ones,
  instead of staying pinned at the settled/open boundary.

## [0.1.1] - 2026-06-11

### Added
- GitHub Actions workflow that publishes to npm on `v*.*.*` tags via npm
  trusted publishing (OIDC).
- `preversion` / `postversion` / `prepublishOnly` scripts for one-command releases.
- `CHANGELOG.md` and `RELEASING.md`.

Note: no changes to the published package contents (`src`, `bin`, `presets`,
`assets`); this release validates the automated publish pipeline.

## [0.1.0] - 2026-06-11

### Added
- Initial release: DOOM-inspired status bar / HUD for the Claude Code CLI.
- Mugshot tracking session health, plus usage, model, project, and system stats.
- Live subagent list with always-visible AGENTS and TASKS boxes.

[Unreleased]: https://github.com/99LevelsUp/claude-game-bar/compare/v3.1.1...HEAD
[3.1.1]: https://github.com/99LevelsUp/claude-game-bar/compare/v3.1.0...v3.1.1
[3.1.0]: https://github.com/99LevelsUp/claude-game-bar/compare/v3.0.0...v3.1.0
[3.0.0]: https://github.com/99LevelsUp/claude-game-bar/compare/v2.2.0...v3.0.0
[2.2.0]: https://github.com/99LevelsUp/claude-game-bar/compare/v2.1.0...v2.2.0
[2.1.0]: https://github.com/99LevelsUp/claude-game-bar/compare/v2.0.0...v2.1.0
[2.0.0]: https://github.com/99LevelsUp/claude-game-bar/compare/v1.0.0...v2.0.0
[1.0.0]: https://github.com/99LevelsUp/claude-game-bar/compare/v0.16.0...v1.0.0
[0.16.0]: https://github.com/99LevelsUp/claude-game-bar/compare/v0.15.0...v0.16.0
[0.15.0]: https://github.com/99LevelsUp/claude-doom-statusbar/compare/v0.14.0...v0.15.0
[0.14.0]: https://github.com/99LevelsUp/claude-doom-statusbar/compare/v0.13.1...v0.14.0
[0.13.1]: https://github.com/99LevelsUp/claude-doom-statusbar/compare/v0.13.0...v0.13.1
[0.13.0]: https://github.com/99LevelsUp/claude-doom-statusbar/compare/v0.12.1...v0.13.0
[0.12.1]: https://github.com/99LevelsUp/claude-doom-statusbar/compare/v0.12.0...v0.12.1
[0.12.0]: https://github.com/99LevelsUp/claude-doom-statusbar/compare/v0.11.6...v0.12.0
[0.6.0]: https://github.com/99LevelsUp/claude-doom-statusbar/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/99LevelsUp/claude-doom-statusbar/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/99LevelsUp/claude-doom-statusbar/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/99LevelsUp/claude-doom-statusbar/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/99LevelsUp/claude-doom-statusbar/compare/v0.1.1...v0.2.0
[0.1.1]: https://github.com/99LevelsUp/claude-doom-statusbar/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/99LevelsUp/claude-doom-statusbar/releases/tag/v0.1.0
