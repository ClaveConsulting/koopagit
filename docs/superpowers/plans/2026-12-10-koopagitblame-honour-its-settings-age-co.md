# Plan: KoopaGitBlame honours its settings, age colouring, highlight, tooltip, View menu, columns

**Goal:** KoopaGitBlame applies its settings page, colours lines by age, highlights a commit's lines,
shows commit details on hover, has File/Edit/View menus, extra columns and sideways scrolling; the
tab-size settings apply to Blame, UDiff and the built-in diff pane.

**Spec:** `docs/superpowers/specs/2026-12-10-koopagitblame-honour-its-settings-age-co-design.md`

## Drift

- The spec's line numbers match the tree (commit 7534164); nothing moved.
- `linecols::Line` is built with struct literals in `diffload.rs` and with `Line::plain` in
  `diffcaret.rs` and `diffpane.rs` tests. `Line` gets a `tab` field and `Line::plain` a tab argument.
- The conflict viewer (three-way KoopaGitMerge) also expands tabs through `viewers::display`. The
  spec names only the two-way view for `TortoiseGitMerge\TabSize`, so the conflict viewer keeps
  `DEFAULT_TAB_SIZE`.
- The settings page keeps `BlameNewColor`, `BlameOldColor` and `BlameTabSize` at the top level, not
  under `TortoiseGitBlame\`. The window reads the same keys; the dark keys sit beside them.
- Slint's `Tooltip` takes styled text. The tooltip uses custom content (a plain `Text`) so a commit
  message is never read as markdown.

## Global constraints

- Settings keys: `TortoiseGitBlame\Workspace\` + `DetectMovedOrCopiedLines` (0..4, else Disabled),
  `DetectMovedOrCopiedLinesNumCharactersWithinFile` (20), `DetectMovedOrCopiedLinesNumCharactersFromFiles` (40),
  `IgnoreWhitespace` (0), `OnlyFirstParent` (0), `ShowAuthor` (1), `ShowDate` (0), `ShowFilename` (0),
  `ShowOriginalLineNumber` (0), `ColorAge` (1).
- Colours as `COLORREF` decimal: `BlameNewColor` 5308415, `BlameOldColor` 16777215,
  `BlameNewColorDark` 20560, `BlameOldColorDark` 2105376.
- Blame args order: `-c core.quotepath=false blame --porcelain`, detect args, `-w`, `--first-parent`,
  revision, `--`, path. A revision starting with `-` is refused.
- Tab sizes: `BlameTabSize`, `UDiffTabSize`, `TortoiseGitMerge\TabSize`; missing, not a number, 0
  or above 64 gives 4.
- Tooltip: body cut after 15 lines (a line counts once per 70 chars) then `...`; whole text cut at
  8000 chars then `...`.
- Menu labels exactly as the spec's "Menu bar" section. Every View item saves its key at once.
- Every change ends with `cargo fmt --check`, clippy `-D warnings` and `cargo test` passing.

## File list

- `crates/koopagit-core/src/blame.rs`: `DetectMoved`, `BlameOptions` (`from_settings`, `args`), key
  constants, per-line `filename`, `committer_time`, `Blame::age_order`, commit bodies query.
- `crates/koopagit-core/src/diff.rs`: `DEFAULT_TAB_SIZE`, tab argument on the column functions,
  `DiffOptions::tab_size`.
- `crates/koopagit-core/src/linecols.rs`: tab size in `LineCols` and `Line`.
- `crates/koopagit-core/src/diffload.rs`: `file_diff` expands with `opts.tab_size`; `FileDiff::tab_size`.
- `crates/koopagit-dialogs/src/blame.rs` (new): the blame window, rows, age colour, tooltip text,
  menu actions, re-run on a worker.
- `crates/koopagit-dialogs/src/viewers.rs`: blame code removed (re-export `run_blame`), UDiff tab
  size and sideways scrolling, two-way `diff_options` tab size.
- `crates/koopagit-dialogs/src/diffpane.rs`: `tab_setting`, tab size in `apply_font` and `pane_options`.
- `crates/koopagit-dialogs/src/diffcaret.rs`: tests follow the new signatures.
- `crates/koopagit-dialogs/src/format.rs`: `colorref_rgb` (moved from `log.rs`).
- `crates/koopagit-dialogs/src/log.rs`: uses the shared `colorref_rgb`.
- `crates/koopagit-dialogs/src/settings/pages.rs`: blame key constants, `TortoiseGitMerge\TabSize`.
- `crates/koopagit-dialogs/src/lib.rs`: the new `blame` module.
- `crates/koopagit-ui/ui/viewers.slint`: `BlameRow`, BlameViewer columns, colours, highlight,
  tooltip, menu bar, h-scroll; UDiffViewer h-scroll.
- `crates/koopagit-ui/ui/diffpane.slint`: `DiffPane.tab-size`.
- `docs/divergences.md`: the rows the spec's divergences section lists.

## Tasks

### Task 1: blame options from the settings

Deliverable: `git blame` runs with the settings page's detect level, counts, whitespace and
first-parent options. Spec: "Blame options from the settings"; tests for `args`, `from_settings`
and a real `-M` / `--first-parent` blame. Files: core `blame.rs`, `settings/pages.rs` (constants),
`viewers.rs` (`run_blame` uses `from_settings`). Produces `DetectMoved` with `from_index(u32)` and
`index() -> u32`, `BlameOptions::from_settings(&Settings) -> BlameOptions`,
`BlameOptions::args(&self, rel_path: &str) -> Result<Vec<String>>`, and public key constants
`KEY_DETECT`, `KEY_WITHIN_CHARS`, `KEY_FROM_CHARS`, `KEY_IGNORE_WS`, `KEY_FIRST_PARENT`.

### Task 2: line file names, commit times and age order

Deliverable: blame data knows each line's path, each commit's committer time and the commits'
age rank. Spec: "Line file names and commit order"; `parse_porcelain` and `age_order` tests. Files:
core `blame.rs`. Produces `BlameLine::filename`, `BlameCommit::committer_time`,
`Blame::age_order(&self) -> HashMap<String, usize>`.

### Task 3: tab sizes

Deliverable: `BlameTabSize`, `UDiffTabSize` and `TortoiseGitMerge\TabSize` set the tab width of
Blame, UDiff and the built-in diff pane. Spec: "Tab width"; tests for the column functions with
tab 2 and 8, `file_diff` with 8, `tab_setting`, the settings page. Files: core `diff.rs`,
`linecols.rs`, `diffload.rs`; dialogs `diffpane.rs`, `diffcaret.rs`, `viewers.rs`, `pages.rs`;
`diffpane.slint`; divergences ("Diff font"). Produces `diffpane::tab_setting(&Settings, &str) ->
usize`, `DiffOptions::tab_size`, `FileDiff::tab_size`, `display_line(line, tab)`.

### Task 4: the blame window's rows, columns, age colour and highlight

Deliverable: the blame code lives in `dialogs/src/blame.rs`; rows carry file name, original line,
commit index, age colours; the window shows the column toggles' columns, the age colour and the
same-commit highlight, all read from the settings. Spec: "The blame window" (Rows, Columns, Age
colour, Same-commit highlight); tests for `inter_color`, `age_slider`, `blame_rows`. Files: dialogs
`blame.rs`, `viewers.rs`, `lib.rs`, `format.rs`, `log.rs`; `viewers.slint`; divergences
("Conflict, UDiff and Blame viewers", "Colors / Blame / UDiff pages"). Produces `BlameView` (the
column toggles), `blame_rows(&Blame, &BlameView, tab) -> Vec<BlameRow>`, `inter_color`,
`age_slider`, `format::colorref_rgb`.

### Task 5: the menu bar and running blame again

Deliverable: File, Edit and View menus; View items save their keys, and the blame options run
blame again on a worker with `Blaming...`, stale results dropped, the current line kept. Spec:
"Loading", "Running again", "Menu bar"; divergences ("TortoiseGitBlame"). Files: dialogs
`blame.rs`, `viewers.slint`, `docs/divergences.md`.

### Task 6: the commit tooltip

Deliverable: hovering the blame columns shows revision, file name (when the rule says), author,
date and message with body. Spec: "Tooltip"; tooltip text tests. Files: core `blame.rs`
(`Repo::commit_bodies(&[String]) -> Result<HashMap<String, String>>`), dialogs `blame.rs`
(`tooltip_text`), `viewers.slint`.

### Task 7: sideways scrolling in Blame and UDiff

Deliverable: long lines scroll sideways with Shift+wheel, the horizontal wheel, Left/Right and a
scroll bar. Spec: "Sideways scrolling"; divergences ("Viewer arrow/Home/End keys"). Files:
`viewers.slint`, dialogs `blame.rs`, `viewers.rs` (`max-cols`).

## Spec coverage

Blame options: task 1. Line file names and commit order: task 2. Tab width: task 3. Rows, columns,
age colour, highlight: task 4. Loading, running again, menu bar: task 5. Tooltip: task 6. Sideways
scrolling: task 7. Divergences: tasks 3, 4, 5, 7. Tests: in each task.
