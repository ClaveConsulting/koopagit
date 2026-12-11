# KoopaGitBlame: honour its settings, age colouring, same-commit highlight, hover info, View menu and extra columns

Issue: #95

## Goal

KoopaGitBlame does what TortoiseGitBlame's settings page and its View menu offer
(`docs/spec/spec-dialogs-3.md` §5, `docs/spec/spec-menus.md` §9):

1. The KoopaGitBlame settings page is applied when blame runs: "Detect moved or copied lines"
   with its two character counts, "Ignore whitespace" and "Only consider first parents on blame".
2. `BlameTabSize` sets the tab width of KoopaGitBlame, `UDiffTabSize` that of KoopaGitUDiff, and
   `TortoiseGitMerge\TabSize` that of the built-in diff pane (Log, Compare Revisions,
   KoopaGitMerge's two-way view).
3. "Color by age": the text of each line is drawn on a background between the "Older lines" and
   the "Recently modified lines" colour of the settings page, by the age of the line's commit.
4. Clicking a line highlights every line of the same commit.
5. Hovering the blame columns of a line shows the commit's details in a tooltip.
6. The window has a menu bar with File, Edit and View menus. View holds upstream's column
   toggles, the blame options of point 1 and "Color by age, continuous".
7. "File name" and "Original line number" columns exist, off by default as upstream.
8. Long lines scroll sideways in KoopaGitBlame and KoopaGitUDiff.

The mapping from settings to `git blame` arguments and the age-colour function have unit tests.

## What is wrong today

Line numbers are from commit 7534164.

- `crates/koopagit-dialogs/src/viewers.rs:1503-1509` runs blame with
  `BlameOptions { rev, ..Default::default() }`. No setting of the Blame page reaches `git blame`.
- `BlameOptions` (`crates/koopagit-core/src/blame.rs:98-110`) has `detect_moved` and
  `detect_copied` booleans. They cannot express the five levels of the setting or the two
  character counts.
- `blame_rows` (`viewers.rs:1473-1497`) shades alternate commit groups. It has no age colour.
  `BlameRow` (`crates/koopagit-ui/ui/viewers.slint:393-402`) has no file name and no original line
  number.
- Only the clicked line is highlighted (`viewers.slint:417`). The commit's details show in the
  status line on click (`viewers.rs:1530-1549`), and never on hover.
- The window has no menu (`viewers.slint:404-485`).
- `koopagit_core::diff::TAB_WIDTH` (`crates/koopagit-core/src/diff.rs:131`) fixes every tab stop
  at 4 columns. `display_line`, `display_col`, `char_at_col` and `linecols::advance` use it.
  `BlameTabSize` and `UDiffTabSize` are only shown on the settings pages
  (`crates/koopagit-dialogs/src/settings/pages.rs:1074`, `:1184`). `TortoiseGitMerge\TabSize`
  does not exist in KoopaGit.
- The text of KoopaGitBlame and KoopaGitUDiff rows is cut at the window's right edge
  (`viewers.slint:370-376`, `:440`). There is no way to see the rest of a long line.

## How TortoiseGitBlame does it

Read from upstream `src/TortoiseGitBlame/TortoiseGitBlameDoc.cpp`, `TortoiseGitBlameView.cpp`,
`BlameDetectMovedOrCopiedLines.h`, `BlameIndexColors.h`, `src/Resources/TortoiseGitBlameENG.rc`
and `src/TortoiseMerge/BaseView.cpp`:

- **Settings keys.** The blame window reads and writes its options with `theApp.GetInt` /
  `WriteInt`. These live in `Software\TortoiseGit\TortoiseGitBlame\Workspace\<Name>`, the same keys
  the settings page writes. KoopaGit already stores the page's options as
  `TortoiseGitBlame\Workspace\<Name>`.
- **Blame arguments** (`OnOpenDocument`). `DetectMovedOrCopiedLines` is an index, 0 to 4:
  0 nothing, 1 `-M<within>`, 2 `-C<from>`, 3 `-C -C<from>`, 4 `-C -C -C<from>`. `<within>` is
  `DetectMovedOrCopiedLinesNumCharactersWithinFile` (default 20), `<from>` is
  `DetectMovedOrCopiedLinesNumCharactersFromFiles` (default 40). `IgnoreWhitespace` = 1 adds `-w`.
  `OnlyFirstParent` = 1 makes the blame consider first parents only; upstream does it with a
  `rev-list --first-parent` file passed as `-S`. The command is
  `git blame -p <options> <rev> -- <path>`.
- **Show complete log, Follow renames.** They only choose what the log pane lists: the file's whole
  history (with or without following renames) or only the commits in the blame. They do not
  change the blame.
- **View menu**, in order: Next, Previous, separator, "Toolbars and Docking Windows", "Status
  Bar", separator, "Show log ID instead of SHA-1", "Show author", "Show date", "Show file name",
  "Show original line number", separator, submenu "Detect moved or copied lines" ("Disabled",
  "Within file", "From modified files", "At file creation", "From existing files"), "Ignore
  whitespace", separator, "Show complete log", "Follow renames", "Only consider first parents on
  blame", separator, "Color by age, continuous", "Enable syntax highlighting", "Dark Mode",
  separator, "Wrap long lines".
- **Defaults** (keys under `Workspace`): `ShowAuthor` 1, `ShowDate` 0, `ShowFilename` 0,
  `ShowOriginalLineNumber` 0, `ShowLogID` 0, `ColorAge` 1 (0 in high-contrast mode). Every toggle
  writes its key at once. The column toggles only resize the margin. The blame options (moved or
  copied lines, whitespace, first parent, complete log, follow renames) run the blame again.
- **Margin columns**, left to right: revision (short SHA-1), author, date, file name, original
  line number (`%5d`), then the editor's line numbers and the text. The columns are printed on
  the first row of each run of one commit. When the file name column is shown, a change of file
  also starts a new run. When the original line number is shown, every row is printed.
- **Age colour** (`GetLineColor`). `slider = (N - index) * 100 / (N + 1)`, where `index` is the
  commit's position in the log pane's list (0 is the newest) and `N` the list's length. The colour
  is `InterColor(old, new, slider)`: each channel is `(new * slider + old * (100 - slider)) / 100`,
  integer maths. Light colours are `BlameNewColor` RGB(255,255,80) and `BlameOldColor`
  RGB(255,255,255). Dark colours are `BlameNewColorDark` RGB(80,80,0) and `BlameOldColorDark`
  RGB(32,32,32); no settings page shows those two. The colour is the background of the text area,
  not of the margin. A line whose commit is not in the list, and every line when "Color by age" is
  off, has the window background.
- **Same-commit highlight.** A click selects the line's commit. Every line of a selected commit
  gets the highlight background in both the margin and the text area, over the age colour.
  Ctrl+click adds or removes a commit.
- **Tooltip.** Hovering the margin shows:
  `Revision: <full SHA-1>`, then `File name: <path>` when lines may come from other files, then
  `Author: <name> <<email>>`, `Date: <date>`, `Message:`, the subject, and the body cut after
  about 15 lines with `...`. The whole text is cut at 8000 characters.
- **Tab width.** `SCI_SETTABWIDTH` with `BlameTabSize` (default 4). TortoiseGitMerge clamps
  `Software\TortoiseGitMerge\TabSize` (default 4) to its own limits.

## Design

### Blame options from the settings (`koopagit-core::blame`)

`BlameOptions` replaces `detect_moved` and `detect_copied` with:

```rust
pub enum DetectMoved {
    Disabled,
    WithinFile,
    FromModifiedFiles,
    AtFileCreation,
    FromExistingFiles,
}

pub struct BlameOptions {
    pub rev: Option<String>,
    pub detect: DetectMoved,
    /// Characters for `-M` (`...NumCharactersWithinFile`, default 20).
    pub within_file_chars: u32,
    /// Characters for `-C` (`...NumCharactersFromFiles`, default 40).
    pub from_files_chars: u32,
    pub ignore_whitespace: bool,
    pub first_parent: bool,
}
```

- `Default` gives `Disabled`, 20, 40, `false`, `false` and no revision.
- `DetectMoved::from_index(u32)` maps 0 to 4 to the five values. Any other value is `Disabled`.
  `DetectMoved::index()` maps back.
- `BlameOptions::from_settings(&Settings)` reads `TortoiseGitBlame\Workspace\` +
  `DetectMovedOrCopiedLines`, `DetectMovedOrCopiedLinesNumCharactersWithinFile`,
  `DetectMovedOrCopiedLinesNumCharactersFromFiles`, `IgnoreWhitespace` and `OnlyFirstParent`,
  with the defaults above. The key names are constants in `blame.rs`, and the settings page uses
  the same constants.
- `BlameOptions::args(&self, rel_path) -> Result<Vec<String>>` builds the argument list that
  `Repo::blame` runs, so tests check it without a repository:
  `-c core.quotepath=false blame --porcelain`, then the detect arguments (`-M20`; `-C40`;
  `-C -C40`; `-C -C -C40`, each `-C` a separate argument), then `-w`, then `--first-parent`,
  then the revision, then `--` and the path. A revision starting with `-` is refused, as today.
- KoopaGit keeps `--first-parent` instead of upstream's `-S` file. Git has had it since 2.23, and
  the result is the same.

### Line file names and commit order (`koopagit-core::blame`)

- `BlameLine` gets `filename: String`: the path of the line in its commit. `parse_porcelain` sets
  it from the `filename` header of the line's group. A group without its own `filename` header
  takes the commit's `filename`. Git repeats the header for a commit only when that commit's lines
  come from more than one path (`-C`), so this is the line's true path.
- `BlameCommit` gets `committer_time: i64`, parsed from `committer-time`.
- `Blame::age_order(&self) -> HashMap<String, usize>` ranks the commits that appear in the blame,
  newest first: by `committer_time` descending, then by commit id. The all-zero id ("Not
  Committed Yet") gets no rank.

### Tab width (`koopagit-core::diff`, `linecols`, `diffload`)

- `TAB_WIDTH` becomes `DEFAULT_TAB_SIZE: usize = 4`.
- `display_line`, `display_col` and `char_at_col` take a `tab: usize` argument. `LineCols::new`
  takes it too, and the index keeps it, so its `display_col` and `char_at_col` agree with how the
  line was drawn. `linecols::Line` carries the tab size for its plain (not indexed) case.
- `DiffOptions` gets `tab_size: usize`. Its `Default` becomes a hand-written impl with
  `tab_size: DEFAULT_TAB_SIZE`; the other fields keep their defaults. `file_diff` and
  `lines_diff` expand tabs with `opts.tab_size`, and `FileDiff` records `tab_size`. The caret,
  selection and drawing code (`diffcaret.rs`, `diffpane.rs`) take the tab size from the
  `FileDiff` they work on, never from a constant.
- `crate::diffpane::tab_setting(s, key) -> usize` (in `koopagit-dialogs`) reads a tab size. A
  missing value, a value that is not a number, 0, or a value above 64 gives 4. The limit keeps a
  mistyped value from making every tab a page wide.
- The built-in diff pane uses `TortoiseGitMerge\TabSize`. `apply_font` also stores the tab size in
  the pane's global, and `pane_options` copies it into the `DiffOptions` it returns. KoopaGitMerge's
  two-way view (`viewers::diff_options`) does the same. So the Log, Compare Revisions and
  KoopaGitMerge all use the setting.
- The Diff Viewer settings page gets `Tab size:` → `TortoiseGitMerge\TabSize`, default 4, under
  its Font group, after "Font size:".
- KoopaGitUDiff expands tabs with `UDiffTabSize`, KoopaGitBlame with `BlameTabSize`.

### The blame window (`koopagit-dialogs`)

The blame code moves from `viewers.rs` to a new module `crates/koopagit-dialogs/src/blame.rs`.
`viewers::run_blame` keeps its name as a re-export, so `diffcmd.rs` does not change.

**Loading.** `run_blame` reads the settings once, builds `BlameOptions::from_settings` with the
command's revision, and runs the first blame before the window shows, as today. The blame and its
derived data live in one `Rc<RefCell<…>>` that the callbacks share, so a new blame can replace it.

**Running again.** A blame option chosen in the View menu writes its key, saves the settings and
runs the blame again on a worker thread. The status line says `Blaming...` until it ends. A
counter drops the result of a run that a later choice made stale. On success the rows are replaced
and the current line keeps its line number, clamped to the new length. On failure the old rows
stay and the status line shows the error.

**Rows.** `BlameRow` becomes:

| field | content |
|---|---|
| `line-no` | final line number |
| `commit` | first 8 hex digits |
| `author`, `date` | as today |
| `filename` | the line's `filename` |
| `orig-line` | original line number |
| `text` | the display text, tabs expanded with `BlameTabSize` |
| `commit-index` | the index of the line's commit in a list of the blame's commits |
| `first-of-group` | see below |
| `age-light`, `age-dark` | the age colour for a light and a dark background |
| `aged` | false for "Not Committed Yet" lines |

`shade` goes away. `first-of-group` is true when the commit differs from the previous line's, or
the file name column is shown and the file name differs from the previous line's, or the original
line number column is shown. `blame_rows(blame, view)` takes the column toggles, so a toggle of
"Show file name" or "Show original line number" rebuilds the rows. Other column toggles only
change what the window shows.

**Columns.** Left to right: commit, author, date, file name, original line number, line number,
separator, text. Commit and line number always show. The other four follow `ShowAuthor` (default
on), `ShowDate` (default off), `ShowFilename` (default off) and `ShowOriginalLineNumber` (default
off), all under `TortoiseGitBlame\Workspace\`. The file name column is as wide as the longest line
file name, at most 40 characters; a longer name is elided. The original line number column is 5
characters wide and right-aligned, like the line number. The commit, author, date and file name
are drawn only on a row with `first-of-group`. The original line number is drawn on every row
(the rule above makes every row first of its group then).

Showing the date only when asked is a change for users: KoopaGit shows it today. It follows
upstream's default. A user who wants it turns on "Show date" once, and the choice is saved.

**Age colour.** A function in `blame.rs`:

```rust
/// Upstream's `InterColor`: per channel `(new * slider + old * (100 - slider)) / 100`,
/// with `slider` clamped to 0..=100.
pub fn inter_color(old: [u8; 3], new: [u8; 3], slider: u32) -> [u8; 3];

/// Upstream's slider for a commit at `rank` (0 = newest) of `n` commits.
pub fn age_slider(rank: usize, n: usize) -> u32 { ((n - rank) * 100 / (n + 1)) as u32 }
```

Each row's `age-light` is `inter_color(BlameOldColor, BlameNewColor, slider)` and `age-dark` the
same with `BlameOldColorDark` and `BlameNewColorDark`. Colours are read as `COLORREF` decimal
values (`0x00BBGGRR`), with upstream's defaults: `BlameNewColor` 5308415, `BlameOldColor`
16777215, `BlameNewColorDark` 20560, `BlameOldColorDark` 2105376. The `COLORREF` to RGB helper
that `log.rs` has (`colorref_rgb`) moves to a shared place and both use it. `N` is the number of
ranked commits in the blame and `rank` comes from `Blame::age_order`.

The window draws the age colour as the background of the text column only (the line number,
separator and text), as upstream. It uses `age-dark` when `Theme.dark` is true, else `age-light`.
With "Color by age, continuous" off (`ColorAge` = 0), or on a row whose `aged` is false, the text
column has the window background (`Theme.diff-bg`). `ColorAge` defaults to 1.

**Same-commit highlight.** The window has `current-commit: int`, set with `current`. Every row
whose `commit-index` equals it gets `Theme.selection` across the whole row, over the age colour.
The current row also gets a 1 px `ViewerStyle.current-border` outline, as the conflict viewer marks
its current row. Before any line is current, nothing is highlighted. The details in the status
line on click stay.

**Tooltip.** The blame columns of each row (commit to original line number) hold a Slint
`Tooltip`. Its text comes from a pure callback `line-tip(int, int) -> string` that takes the row
and a `tips-version` number, so the text is rebuilt when commit bodies arrive. The text is:

```
Revision: <full SHA-1>
File name: <line's file name>
Author: <author> <<email>>
Date: <date as in the date column>
Message:
<subject>
<body>
```

- The "File name" line shows when the line's file name differs from the blamed path, or the
  detect setting is "From modified files" or above.
- `<body>` is the commit message after the subject line and the blank line after it. It is cut
  after 15 lines, counting a line of more than 70 characters as one line per 70 characters, and
  then ends with `...`, as upstream counts. With no body, the subject is the last line.
- The whole text is cut at 8000 characters, then `...` is added.
- Bodies come from one `git log --no-walk=unsorted --stdin --format=%H%x00%b%x1e` run on a worker
  after each blame, with the commit ids on stdin. Until it ends, or when it fails, the tooltip
  shows the text without a body. The all-zero commit is not sent, and its tooltip has no body.
- The tooltip is not shown over the line number or the text.

**Menu bar.** A Slint `MenuBar`, like the revision graph window's:

- **File**: "Settings..." runs `/command:settings /page:blame`; separator; "Exit" closes the
  window.
- **Edit**: "Copy" copies the current line, as Ctrl+C does today.
- **View**, in upstream's order with the items KoopaGit has:
  - "Show author", "Show date", "Show file name", "Show original line number" (checkable)
  - separator
  - submenu "Detect moved or copied lines": "Disabled", "Within file", "From modified files",
    "At file creation", "From existing files". The current value is checked, as a radio group.
  - "Ignore whitespace" (checkable)
  - "Only consider first parents on blame" (checkable)
  - separator
  - "Color by age, continuous" (checkable)

Every View item writes its `TortoiseGitBlame\Workspace\` key with `Settings::set` /
`set_bool` and saves the settings at once. The detect submenu, "Ignore whitespace" and "Only
consider first parents on blame" run the blame again. The column items rebuild or redraw the rows.
"Color by age, continuous" only redraws.

Not in the menu, and recorded as divergences: Next and Previous, "Toolbars and Docking Windows",
"Status Bar", "Show log ID instead of SHA-1", "Show complete log", "Follow renames", "Enable
syntax highlighting", "Dark Mode", "Wrap long lines". "Show complete log" and "Follow renames"
only choose what upstream's log pane lists, and KoopaGit has no log pane. Their settings stay on
the settings page and are stored, but nothing reads them.

### Sideways scrolling (KoopaGitBlame and KoopaGitUDiff)

Both windows get the diff pane's pattern:

- Rust sets `max-cols`, the char count of the longest display line.
- The window keeps `h-offset` (a length). The text is drawn at `x = -h-offset` inside a clipped
  area. In KoopaGitBlame only the text column moves; the blame columns, line number and separator
  stay.
- `max-offset` is `max(0, ViewerStyle.col(max-cols + 1) - text area width)`. When it shrinks,
  `h-offset` is clamped to it.
- Shift+wheel and the horizontal wheel change `h-offset`, as in the diff pane. A plain wheel still
  scrolls the list.
- Left and Right scroll by 4 columns. Today neither key does anything in these windows.
- A horizontal scroll bar under the list, drawn and dragged like the diff pane's
  (`diffpane.slint` around line 815), shows when `max-offset` is above 0.

Lines are still drawn whole. The bounded drawing of very long lines stays a diff pane feature.

### `docs/divergences.md`

- "Conflict, UDiff and Blame viewers: colours and fonts": KoopaGitBlame draws the age colours of
  the Blame page (light keys, or upstream's dark keys in a dark theme), and the tab sizes apply.
- "Colors / Blame / UDiff pages": the Blame page's colours and both tab sizes are now applied.
- "Diff font": the Diff Viewer page also has `TortoiseGitMerge\TabSize`, clamped 1 to 64.
- "TortoiseGitBlame": adds the View items not offered and why; the age rank counts only the
  commits in the blame (upstream counts the log pane's list, which is the file's whole history
  when "Show complete log" applies); no Ctrl+click to highlight more than one commit; `ColorAge`
  defaults to on even in high-contrast mode; no hover colour on the margin row.
- "Viewer arrow/Home/End keys": Left and Right scroll KoopaGitBlame and KoopaGitUDiff sideways.

### Tests

In `koopagit-core`:

- `BlameOptions::args`: each of the five detect values with non-default counts (`-M7`, `-C9`,
  `-C -C9`, `-C -C -C9`), `-w`, `--first-parent`, a revision, and the order of all of them
  together. A revision starting with `-` is still refused.
- `BlameOptions::from_settings`: the defaults with no keys; each key read from its
  `TortoiseGitBlame\Workspace\` name; an out-of-range detect value gives `Disabled`.
- A real blame with `-M` and with `--first-parent` on the test fixture runs and parses.
- `parse_porcelain`: `committer-time`; a commit whose lines come from two files gives each line
  its own `filename`; a repeated group without a `filename` header takes the commit's.
- `age_order`: newest first, ties by id, the all-zero commit has no rank.
- `display_line`, `display_col`, `char_at_col` and `LineCols` with tab sizes 2 and 8, and the
  indexed and plain paths giving the same columns.
- `file_diff` with `tab_size` 8 expands tabs to 8 columns and records it.

In `koopagit-dialogs`:

- `inter_color` and `age_slider`: the ends (slider 0 and 100), a middle value, clamping above 100,
  and the default colours for 1, 2 and 3 commits.
- `blame_rows`: `first-of-group` under each column toggle, `aged` false for uncommitted lines,
  tabs expanded with the given size.
- The tooltip text: with and without a body, the "File name" line rule, the 15-line cut with
  long lines counted per 70 characters, the 8000-character cut.
- `tab_setting`: missing, blank, not a number, 0, 65 and 8.
- The settings page lists `TortoiseGitMerge\TabSize` on the Diff Viewer page.

## Out of scope

- A log pane, and with it "Show complete log", "Follow renames" and "Show log ID instead of
  SHA-1".
- Find, Go to line, Next and Previous commit, wrapping and syntax colouring in KoopaGitBlame.
- KoopaGitUDiff's colour settings, which stay a recorded divergence.
- Drawing only the visible part of very long lines in KoopaGitBlame and KoopaGitUDiff.

## To-dos

None.

## Decisions

### Decision 1: How do the blame settings reach `git blame`?

- **Replace the two booleans with a five-level enum and the two counts, built from the settings
  in `koopagit-core`.** Matches the setting's five values and upstream's arguments one to one.
- **Keep the booleans and add counts.** Cannot say "At file creation" (`-C -C`) or "From existing
  files" (`-C -C -C`).

**Recommended:** a five-level enum with the counts.
**Chosen:** a five-level enum with the counts.
**Why:** the setting has five levels, and no caller uses the booleans except `run_blame`.

### Decision 2: How does "Only consider first parents" reach git?

- **`--first-parent`.** One argument, the same result.
- **Upstream's `rev-list --first-parent` file passed as `-S`.** A temporary file per blame.

**Recommended:** `--first-parent`.
**Chosen:** `--first-parent`.
**Why:** git has had it since 2.23. Upstream's file only served older git versions.

### Decision 3: What does the age colour rank by?

- **The commit's rank among the blame's commits, newest first by committer time, with upstream's
  slider formula.** Upstream's formula, with the list it would use when "Show complete log" does
  not apply.
- **The commit date on a linear scale between the oldest and newest commit.** Not upstream's
  colours, and one very old commit pushes all others to the "new" end.
- **The file's whole history from `git log`, as upstream's log pane.** Needs a second git run for
  a list that nothing else shows.

**Recommended:** the rank among the blame's commits.
**Chosen:** the rank among the blame's commits.
**Why:** KoopaGit has no log pane. The rank gives upstream's even spread of colours, and committer
time is the order `git log` lists commits in.

### Decision 4: Which part of the row does the age colour fill?

- **The text column, as upstream.** The blame columns keep the window background.
- **The commit column, as the issue says.**

**Recommended:** the text column.
**Chosen:** the text column.
**Why:** TortoiseGit is the spec, and upstream colours the text area (`OnSciGetBkColor`), not the
margin.

### Decision 5: Where does the age colour come from in a dark theme?

- **Upstream's dark keys `BlameNewColorDark` and `BlameOldColorDark`, with upstream's defaults.**
- **The light colours with lightness inverted, as the Log graph does.**

**Recommended:** upstream's dark keys.
**Chosen:** upstream's dark keys.
**Why:** upstream has these keys and defaults for exactly this case. Inverting pale yellow and
white gives near-black colours that hardly differ.

### Decision 6: How do the built-in diff pane's tabs get their width?

- **A `tab_size` in `DiffOptions`, recorded in `FileDiff`, and a tab argument on the column
  functions and `LineCols`.** Every caller says which width it uses.
- **A process-wide tab width set once at start.** Fewer signatures change, but tests that set it
  race with each other, and a global in the core library hides who depends on it.

**Recommended:** a `tab_size` passed through.
**Chosen:** a `tab_size` passed through.
**Why:** the drawn text, the caret and the selection must use the same width, and a value carried
with the `FileDiff` guarantees it.

### Decision 7: Does a View menu choice change the saved settings?

- **Yes, at once, as upstream.** The settings page and the next blame window show the choice.
- **Only for this window.** Not upstream.

**Recommended:** save at once.
**Chosen:** save at once.
**Why:** upstream writes every toggle with `WriteInt`, to the same keys the settings page shows.

### Decision 8: Does a blame option chosen in the menu run blame on the UI thread?

- **On a worker, with `Blaming...` in the status line and stale results dropped.**
- **On the UI thread, as the first blame.** A large file's blame freezes the window for seconds.

**Recommended:** on a worker.
**Chosen:** on a worker.
**Why:** the window is already open, and `-C -C -C` on a large file can take long.

### Decision 9: Where does the commit body for the tooltip come from?

- **One `git log --no-walk --stdin` for all the blame's commits, on a worker after each blame.**
- **`git show` for one commit on the first hover.** A git process on the UI thread while the mouse
  moves.
- **No body, subject only.** Less than upstream shows.

**Recommended:** one `git log` on a worker.
**Chosen:** one `git log` on a worker.
**Why:** one process per blame, and hovering never waits for git.

### Decision 10: What does the window's menu bar hold?

- **File (Settings..., Exit), Edit (Copy) and View, each with the items KoopaGit can do.**
- **View only.** A menu bar with one menu looks unfinished next to upstream's four.
- **A toolbar instead of a menu.** Upstream has a menu.

**Recommended:** File, Edit and View.
**Chosen:** File, Edit and View.
**Why:** the File and Edit items reuse actions that exist, and the order of upstream's menus is
kept. Help is left out, as the revision graph window leaves it out.

### Decision 11: Where does the tooltip show?

- **Over the blame columns only, as upstream.**
- **Over the whole row.** A tooltip over the text gets in the way of reading the code.

**Recommended:** over the blame columns.
**Chosen:** over the blame columns.
**Why:** upstream shows it over the margin, and the text stays free to read.
